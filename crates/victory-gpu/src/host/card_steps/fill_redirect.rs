//! GPU read-through from Vice-Tay df01b38 + 44a942b (PR #374 / 01482583).
//! GPL-3.0-or-later. Opt-in on foxhound pre.5; the legacy planner stays intact.
use super::*;

pub(super) fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| crate::switch::on("VICTORY_PLACED_FILL_REDIRECT"))
}

const ELIGIBLE_CPU_FILL: &str = "remaining_cpu_fill_eligible";

#[derive(Default)]
struct Behind {
    steps: Option<(usize, usize)>,
    cause: Option<&'static str>,
    retry_chosen: Vec<Planned>,
}

impl Behind {
    fn refuse(&mut self, steps: Option<(usize, usize)>, cause: &'static str) -> &'static str {
        self.steps = steps;
        self.cause = Some(cause);
        BEHIND_PLACED
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Planned {
    pub(super) index: usize,
    pub(super) level: u32,
    pub(super) redirect: Option<Redirect>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Redirect {
    pub(super) address: usize,
    pub(super) placed: usize,
}

fn plan(
    does: &[Does],
    stage: u32,
    by_order: bool,
    redirect_fills: bool,
    behind: &mut Behind,
) -> Result<Vec<Planned>, &'static str> {
    let takes = |d: &Does| match *d {
        Does::Copy { .. } if stage < 2 => {
            Err("a buffer copy (VICTORY_CARD_STEPS=2 does it on the card)")
        }
        Does::Fill { to: false, .. } => {
            Err("a fill of memory the card cannot be given the bytes of")
        }
        _ => Ok(()),
    };
    let mut taken = vec![false; does.len()];
    let (mut read, mut written) = (Vec::new(), Vec::new());
    let mut more = Vec::new();
    for (i, d) in does.iter().enumerate() {
        match *d {
            Does::Run => return Err("a step of ours runs"),
            Does::Read { asked: true, .. } => return Err("a texture reads it"),
            Does::Copy { asked: true, .. } | Does::Fill { asked: true, .. } => more.push(i),
            _ => {}
        }
    }
    while !more.is_empty() {
        // (Joined once for the round: one by one the 2,800 fills of a frame
        // sorted the ranges each time, 16 ms of the submitting thread.)
        let (mut reads, mut writes) = (Vec::new(), Vec::new());
        for i in std::mem::take(&mut more) {
            takes(&does[i])?;
            taken[i] = true;
            if let Some((r, w)) = reads_writes(&does[i]) {
                if w.0 < w.1 && meet(r, w) {
                    return Err("a copy onto itself");
                }
                reads.push(r);
                writes.push(w);
            }
        }
        join_ranges(&mut read, reads);
        if writes.iter().any(|w| w.0 < w.1) {
            join_ranges(&mut written, writes);
        }
        if taken.iter().filter(|t| **t).count() > MOST {
            return Err("too many steps depend on it");
        }
        for (i, d) in does.iter().enumerate() {
            // A fill that cannot be taken is looked at below.
            if taken[i] || matches!(d, Does::Fill { to: false, .. }) {
                continue;
            }
            if let Some((r, w)) = reads_writes(d)
                && (touched(&written, r) || touched(&written, w) || touched(&read, w))
            {
                more.push(i);
            }
        }
    }
    // A copy at its place in a list comes after what is done in front of all
    // of them: as it should after the steps ahead of it, but not after those
    // behind it that read or write its bytes.
    //
    // Under `by_order` (`VICTORY_PLACED_ORDER=1`), a taken `Fill` behind a
    // card-sourced placed copy `P` whose source lies wholly inside `P`'s
    // destination can read `P`'s source host copy at the matching offset in
    // the front list instead of refusing the whole submission — provided no
    // earlier placed copy or copy anywhere in the submission writes `P`'s
    // source, and no intervening step overwrites the fill's bytes.
    let mut redirects = vec![None; does.len()];
    for (p, d) in does.iter().enumerate() {
        if let Does::Placed {
            dst,
            src,
            len,
            from_cpu,
        } = *d
            && (touched(&read, (dst, dst + len))
                || touched(&written, (dst, dst + len))
                || touched(&written, (src, src + len)))
        {
            let (to, from) = ((dst, dst + len), (src, src + len));
            let in_the_way = |i: usize| {
                reads_writes(&does[i]).is_some_and(|(r, w)| {
                    meet(r, to) || w.0 < w.1 && (meet(w, to) || meet(w, from))
                })
            };
            if !by_order || !redirect_fills {
                let found = (p + 1..does.len()).find(|&i| taken[i] && in_the_way(i));
                if !by_order || found.is_some() {
                    let cause = if by_order {
                        "redirect_disabled"
                    } else {
                        "ordering_disabled"
                    };
                    return Err(behind.refuse(found.map(|i| (p, i)), cause));
                }
                behind.steps = None;
                continue;
            }
            let src_clean = || {
                !does.iter().enumerate().any(|(k, step)| match *step {
                    Does::Copy {
                        dst: cd, len: cl, ..
                    } => meet((cd, cd + cl), from),
                    Does::Placed {
                        dst: pd, len: pl, ..
                    } if k < p => meet((pd, pd + pl), from),
                    Does::GpuWrite { from: gf, to: gt } if k < p => meet((gf, gt), from),
                    _ => false,
                })
            };
            let mut src_checked: Option<bool> = None;
            // What stands between the copy and the step looked at, gathered
            // on the way: the later copies at their places, and what else
            // writes title memory there. (`place.rs` calls `title_written()`
            // for every `Step::Placed`, which clears `gpu_written`: a shader
            // write behind `p` is declared again as a `Step::GpuWrite` behind
            // it.)
            let mut later_placed: Vec<(usize, usize)> = Vec::new();
            let mut writes_between: Vec<(usize, usize)> = Vec::new();
            for r in p + 1..does.len() {
                if taken[r] && in_the_way(r) {
                    let Does::Fill {
                        src: f_src,
                        len: f_len,
                        ..
                    } = does[r]
                    else {
                        return Err(behind.refuse(Some((p, r)), "consumer_is_copy"));
                    };
                    let f_range = (f_src, f_src + f_len);
                    // If a later placed copy before `r` also writes `f_range`,
                    // `p` is shadowed only when that later copy covers `f_range`
                    // completely (and will be validated when the loop reaches it).
                    if let Some(&(ld, le)) = later_placed
                        .iter()
                        .rev()
                        .find(|&&later| meet(later, f_range))
                    {
                        if f_src >= ld && f_src + f_len <= le {
                            continue;
                        }
                        return Err(behind.refuse(Some((p, r)), "partial_newer_copy"));
                    }
                    let inside = f_src >= dst && f_src + f_len <= dst + len;
                    let dst_clean_between = !writes_between.iter().any(|&w| meet(w, f_range));
                    let cause = if from_cpu {
                        Some("upload_source")
                    } else if !inside {
                        Some("partial_coverage")
                    } else if !dst_clean_between {
                        Some("destination_overwritten")
                    } else if !*src_checked.get_or_insert_with(src_clean) {
                        Some("source_overwritten")
                    } else {
                        None
                    };
                    if let Some(cause) = cause {
                        return Err(behind.refuse(Some((p, r)), cause));
                    }
                    redirects[r] = Some(Redirect {
                        address: src + (f_src - dst),
                        placed: p,
                    });
                    continue;
                }
                match does[r] {
                    Does::Placed {
                        dst: pd, len: pl, ..
                    } => later_placed.push((pd, pd + pl)),
                    Does::Copy {
                        dst: cd, len: cl, ..
                    } => writes_between.push((cd, cd + cl)),
                    Does::GpuWrite { from: gf, to: gt } => writes_between.push((gf, gt)),
                    _ => {}
                }
            }
        }
    }
    let order: Vec<usize> = (0..does.len()).filter(|&i| taken[i]).collect();
    // What stays on the CPU and reads what an earlier taken copy writes
    // would read it too early.
    let mut behind: Vec<(usize, usize)> = Vec::new();
    for (i, d) in does.iter().enumerate() {
        if taken[i] {
            if let Some((_, w)) = reads_writes(d)
                && w.0 < w.1
            {
                join_ranges(&mut behind, [w]);
            }
            continue;
        }
        match *d {
            Does::Read { from, to, .. } if touched(&behind, (from, to)) => {
                return Err("a texture or expanded vertices read what it writes");
            }
            Does::Fill { src, len, .. } if touched(&behind, (src, src + len)) => {
                return Err(
                    "a fill of memory the card cannot be given the bytes of reads what it writes",
                );
            }
            _ => {}
        }
    }
    let effective_rw = |i: usize| -> Option<((usize, usize), (usize, usize))> {
        let (r, w) = reads_writes(&does[i])?;
        let r = match redirects[i] {
            Some(Redirect { address, .. }) => (address, address + (r.1 - r.0)),
            None => r,
        };
        Some((r, w))
    };
    let mut out: Vec<Planned> = Vec::with_capacity(order.len());
    // The copies among them, which alone put others behind them or have to
    // stand behind others.
    let mut copies: Vec<usize> = Vec::new();
    for &i in &order {
        let Some((r, w)) = effective_rw(i) else {
            continue;
        };
        let writes = w.0 < w.1;
        let mut level = 0;
        // Behind what writes what this reads or writes, and, if this
        // writes, behind what reads it.
        let ahead: Box<dyn Iterator<Item = usize>> = if writes {
            Box::new(0..out.len())
        } else {
            Box::new(copies.iter().copied())
        };
        for k in ahead {
            let Planned {
                index: j,
                level: at,
                ..
            } = out[k];
            let Some((jr, jw)) = effective_rw(j) else {
                continue;
            };
            if at >= level && (meet(jw, r) || meet(jw, w) || meet(jr, w)) {
                level = at + 1;
            }
        }
        if writes {
            copies.push(out.len());
        }
        out.push(Planned {
            index: i,
            level,
            redirect: redirects[i],
        });
    }
    Ok(out)
}

fn remaining_cpu_reader(
    does: &[Does],
    chosen: &[Planned],
    written: &[(usize, usize)],
    readers_before_copy: bool,
    mut stop: impl FnMut(usize) -> bool,
) -> Option<(usize, usize)> {
    let mut pending = Vec::new();
    for (i, step) in does.iter().enumerate() {
        if let Does::Placed {
            dst,
            src,
            len,
            from_cpu,
        } = *step
        {
            let source_pending = touches(written, src, src + len);
            if from_cpu && source_pending {
                return Some((i, i));
            }
            if source_pending || touches(written, dst, dst + len) {
                pending.push((i, (dst, dst + len)));
            }
        }
    }
    if pending.is_empty() {
        return None;
    }
    // Planned entries follow their original order.
    let mut chosen = chosen.iter().peekable();
    for (i, step) in does.iter().enumerate() {
        if chosen.next_if(|p| p.index == i).is_some() {
            continue;
        }
        let read = match *step {
            Does::Copy { src, len, .. }
            | Does::Fill { src, len, .. }
            | Does::Placed {
                src,
                len,
                from_cpu: true,
                ..
            } => (src, src + len),
            Does::Read { from, to, .. } => (from, to),
            _ => continue,
        };
        if let Some(&(placed, _)) = pending
            .iter()
            .find(|&&(placed, dst)| (readers_before_copy || placed < i) && meet(read, dst))
            && stop(i)
        {
            return Some((placed, i));
        }
    }
    None
}

fn can_promote_fill(does: &[Does], step: usize) -> bool {
    let Does::Fill {
        src, len, to: true, ..
    } = does[step]
    else {
        return false;
    };
    if len == 0 {
        return false;
    }
    let read = (src, src + len);
    let previous = does[..step]
        .iter()
        .rev()
        .find(|d| matches!(**d, Does::Placed { dst, len, .. } if meet(read, (dst, dst + len))));
    matches!(previous, Some(Does::Placed { dst, len, from_cpu: false, .. })
        if *dst <= read.0 && read.1 <= *dst + *len)
}

fn plan_with_flights(
    does: &[Does],
    written: &[(usize, usize)],
    stage: u32,
    by_order: bool,
    redirect_fills: bool,
    behind: &mut Behind,
) -> Result<Vec<Planned>, &'static str> {
    let chosen = plan(does, stage, by_order, redirect_fills, behind)?;
    if !chosen.is_empty()
        && let Some(reader) = remaining_cpu_reader(does, &chosen, written, false, |_| true)
    {
        let (placed, step) = reader;
        let cause = if placed == step {
            "pending_upload_source"
        } else {
            match does[step] {
                Does::Copy { .. } => "remaining_cpu_copy",
                Does::Fill { to: false, .. } => "remaining_cpu_fill_cpu_only",
                Does::Fill { .. } if can_promote_fill(does, step) => ELIGIBLE_CPU_FILL,
                Does::Fill { .. } => "remaining_cpu_fill_without_covering_copy",
                Does::Placed { .. } => "remaining_cpu_placed_copy",
                _ => "remaining_cpu_read",
            }
        };
        if by_order && redirect_fills && cause == ELIGIBLE_CPU_FILL {
            behind.retry_chosen = chosen;
        }
        return Err(behind.refuse(Some(reader), cause));
    }
    Ok(chosen)
}

fn retry_cpu_fills(
    does: &[Does],
    written: &[(usize, usize)],
    stage: u32,
    by_order: bool,
    redirect_fills: bool,
    original: &Behind,
) -> Option<(Vec<Planned>, u64)> {
    if !by_order || !redirect_fills || original.cause != Some(ELIGIBLE_CPU_FILL) {
        return None;
    }
    let mut promoted = Vec::new();
    let still_waits = remaining_cpu_reader(does, &original.retry_chosen, written, false, |i| {
        if matches!(does[i], Does::Fill { asked: false, .. }) && can_promote_fill(does, i) {
            promoted.push(i);
            false
        } else {
            true
        }
    });
    if still_waits.is_some() || promoted.is_empty() {
        return None;
    }
    let mut retry = does.to_vec();
    for &i in &promoted {
        if let Does::Fill { asked, .. } = &mut retry[i] {
            *asked = true;
        }
    }
    let chosen = plan_with_flights(
        &retry,
        written,
        stage,
        by_order,
        redirect_fills,
        &mut Behind::default(),
    )
    .ok()?;
    if !promoted.iter().all(|i| {
        chosen
            .binary_search_by_key(i, |p| p.index)
            .is_ok_and(|at| chosen[at].redirect.is_some())
    }) {
        return None;
    }
    Some((chosen, promoted.len() as u64))
}

fn require_recorded_source<T>(
    recorded: Option<&Arc<T>>,
    resolved: &Arc<T>,
) -> Result<(), &'static str> {
    if recorded.is_some_and(|source| Arc::ptr_eq(source, resolved)) {
        Ok(())
    } else {
        Err("a redirected fill would read a different host copy than the placed copy")
    }
}

pub(super) fn verify_redirect(
    runs: &[&HostList],
    step: (usize, usize),
    resolved: &Arc<Shadow>,
) -> Result<(), &'static str> {
    let list = runs
        .iter()
        .find(|l| std::ptr::from_ref::<HostList>(l) as usize == step.0)
        .ok_or("the placed copy's recorded list is missing")?;
    let deferred = list.deferred();
    let Some(Step::Placed(placed)) = deferred.copies.get(step.1) else {
        return Err("the placed copy's recorded step is missing");
    };
    require_recorded_source(placed.source.as_ref(), resolved)?;
    let _mapping = crate::watch::title_memory_reading_now()
        .ok_or("title memory is being remapped while redirecting a fill")?;
    if crate::inplace::has_alias(placed.src, placed.src + placed.len)
        || crate::inplace::has_alias(placed.dst, placed.dst + placed.len)
    {
        return Err("a redirected fill depends on a placed copy of aliased title memory");
    }
    Ok(())
}

/// The split pass uses the first plan; preparation may promote dependent fills once.
pub(super) fn choose(
    does: &[Does],
    written: &[(usize, usize)],
    stage: u32,
    by_order: bool,
    retry: bool,
    behind: &mut Option<(usize, usize)>,
) -> Result<Vec<Planned>, &'static str> {
    let mut observation = Behind::default();
    let chosen = plan_with_flights(does, written, stage, by_order, true, &mut observation);
    if retry
        && chosen.is_err()
        && let Some((chosen, _)) =
            retry_cpu_fills(does, written, stage, by_order, true, &observation)
    {
        return Ok(chosen);
    }
    *behind = observation.steps;
    chosen
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(
        does: &[Does],
        stage: u32,
        by_order: bool,
        behind: &mut Option<(usize, usize)>,
    ) -> Result<Vec<Planned>, &'static str> {
        let mut observation = Behind {
            steps: *behind,
            ..Behind::default()
        };
        let result = super::plan(does, stage, by_order, true, &mut observation);
        *behind = observation.steps;
        result
    }

    fn copy(dst: usize, src: usize, len: usize, asked: bool) -> Does {
        Does::Copy {
            dst,
            src,
            len,
            asked,
        }
    }

    fn fill(src: usize, len: usize, asked: bool) -> Does {
        Does::Fill {
            src,
            len,
            asked,
            to: true,
        }
    }

    fn stuck(src: usize, len: usize) -> Does {
        Does::Fill {
            src,
            len,
            asked: false,
            to: false,
        }
    }

    #[test]
    fn redirect_refusals_explain_the_same_blocking_steps() {
        let copy_on_card = Does::Placed {
            dst: 200,
            src: 100,
            len: 16,
            from_cpu: false,
        };
        let upload = Does::Placed {
            dst: 200,
            src: 100,
            len: 16,
            from_cpu: true,
        };
        let partial = Does::Placed {
            dst: 200,
            src: 500,
            len: 4,
            from_cpu: false,
        };
        type Case<'a> = (
            &'a [Does],
            &'a [(usize, usize)],
            (usize, usize),
            &'static str,
        );
        let cases: &[Case<'_>] = &[
            (&[upload, fill(200, 8, true)], &[], (0, 1), "upload_source"),
            (
                &[copy_on_card, fill(212, 8, true)],
                &[],
                (0, 1),
                "partial_coverage",
            ),
            (
                &[copy_on_card, partial, fill(200, 8, true)],
                &[],
                (0, 2),
                "partial_newer_copy",
            ),
            (
                &[upload, fill(400, 4, true)],
                &[(100, 116)],
                (0, 0),
                "pending_upload_source",
            ),
            (
                &[copy_on_card, fill(200, 4, true), fill(204, 4, false)],
                &[(100, 116)],
                (0, 2),
                ELIGIBLE_CPU_FILL,
            ),
            (
                &[copy_on_card, fill(200, 4, true), stuck(204, 4)],
                &[(100, 116)],
                (0, 2),
                "remaining_cpu_fill_cpu_only",
            ),
            (
                &[copy_on_card, fill(200, 4, true), fill(212, 8, false)],
                &[(100, 116)],
                (0, 2),
                "remaining_cpu_fill_without_covering_copy",
            ),
        ];
        for &(steps, air, pair, cause) in cases {
            let mut behind = Behind::default();
            assert_eq!(
                plan_with_flights(steps, air, 2, true, true, &mut behind),
                Err(BEHIND_PLACED)
            );
            assert_eq!(behind.steps, Some(pair));
            assert_eq!(behind.cause, Some(cause));
        }
    }

    #[test]
    fn retry_redirects_a_second_fill_whose_range_is_not_in_the_flights() {
        let placed = Does::Placed {
            dst: 200,
            src: 100,
            len: 16,
            from_cpu: false,
        };
        let does = [placed, fill(200, 4, true), fill(204, 4, false)];
        let air = [(100, 116), (200, 204)];
        assert!(!touches(&air, 204, 208));
        let mut refusal = Behind::default();
        assert_eq!(
            plan_with_flights(&does, &air, 2, true, true, &mut refusal),
            Err(BEHIND_PLACED)
        );
        assert_eq!(refusal.steps, Some((0, 2)));
        let (chosen, promoted) = retry_cpu_fills(&does, &air, 2, true, true, &refusal).unwrap();
        assert_eq!(promoted, 1);
        assert_eq!(
            chosen,
            [
                Planned {
                    index: 1,
                    level: 0,
                    redirect: Some(Redirect {
                        address: 100,
                        placed: 0
                    })
                },
                Planned {
                    index: 2,
                    level: 0,
                    redirect: Some(Redirect {
                        address: 104,
                        placed: 0
                    })
                },
            ]
        );
        assert!(retry_cpu_fills(&does, &air, 2, true, false, &refusal).is_none());
    }

    #[test]
    fn retry_keeps_the_original_refusal_if_a_cpu_only_fill_remains() {
        let placed = Does::Placed {
            dst: 200,
            src: 100,
            len: 16,
            from_cpu: false,
        };
        let does = [
            placed,
            fill(200, 4, true),
            fill(204, 4, false),
            stuck(208, 4),
        ];
        let air = [(100, 116), (200, 204)];
        let mut refusal = Behind::default();
        assert_eq!(
            plan_with_flights(&does, &air, 2, true, true, &mut refusal),
            Err(BEHIND_PLACED)
        );
        assert_eq!(refusal.cause, Some(ELIGIBLE_CPU_FILL));
        let promoted = retry_cpu_fills(&does, &air, 2, true, true, &refusal);
        assert!(promoted.is_none());
        assert_eq!(refusal.steps, Some((0, 2)));
    }

    #[test]
    fn retry_counts_only_fills_left_out_of_the_first_plan() {
        let placed = Does::Placed {
            dst: 200,
            src: 100,
            len: 16,
            from_cpu: false,
        };
        let does = [
            copy(200, 400, 4, true),
            placed,
            fill(200, 4, false),
            fill(204, 4, false),
        ];
        let air = [(100, 116), (400, 404)];
        let mut refusal = Behind::default();
        assert_eq!(
            plan_with_flights(&does, &air, 2, true, true, &mut refusal),
            Err(BEHIND_PLACED)
        );
        assert_eq!(refusal.steps, Some((1, 3)));
        let (chosen, promoted) = retry_cpu_fills(&does, &air, 2, true, true, &refusal).unwrap();
        assert_eq!(promoted, 1);
        assert_eq!(
            chosen.iter().map(|p| p.index).collect::<Vec<_>>(),
            [0, 2, 3]
        );
    }

    #[test]
    fn retry_never_skips_the_earlier_write_to_the_recorded_source() {
        let placed = Does::Placed {
            dst: 200,
            src: 100,
            len: 16,
            from_cpu: false,
        };
        let does = [
            Does::GpuWrite { from: 104, to: 108 },
            fill(400, 4, true),
            placed,
            fill(204, 4, false),
        ];
        let air = [(100, 116), (400, 404)];
        let mut refusal = Behind::default();
        assert_eq!(
            plan_with_flights(&does, &air, 2, true, true, &mut refusal),
            Err(BEHIND_PLACED)
        );
        assert_eq!(refusal.steps, Some((2, 3)));
        assert_eq!(refusal.cause, Some(ELIGIBLE_CPU_FILL));
        assert!(retry_cpu_fills(&does, &air, 2, true, true, &refusal).is_none());
    }

    #[test]
    fn read_through_still_waits_for_an_untaken_cpu_reader_of_a_pending_copy() {
        let placed = Does::Placed {
            dst: 200,
            src: 100,
            len: 16,
            from_cpu: false,
        };
        let redirected = fill(200, 4, true);
        let air = [(100, 116), (200, 204)];
        assert_eq!(
            plan_with_flights(
                &[placed, redirected],
                &air,
                2,
                true,
                true,
                &mut Behind::default()
            ),
            Ok(vec![Planned {
                index: 1,
                level: 0,
                redirect: Some(Redirect {
                    address: 100,
                    placed: 0
                })
            }]),
        );
        for reader in [
            Does::Read {
                from: 204,
                to: 208,
                asked: false,
            },
            fill(204, 4, false),
            copy(400, 204, 4, false),
            Does::Placed {
                dst: 400,
                src: 204,
                len: 4,
                from_cpu: true,
            },
        ] {
            let mut behind = Behind::default();
            assert_eq!(
                plan_with_flights(
                    &[placed, redirected, reader],
                    &air,
                    2,
                    true,
                    true,
                    &mut behind
                ),
                Err(BEHIND_PLACED),
                "{reader:?}",
            );
            assert_eq!(behind.steps, Some((0, 2)));
        }
    }

    #[test]
    fn read_through_requires_the_recorded_backing_even_if_the_ranges_match() {
        let recorded = Arc::new((100, 116));
        let another = Arc::new((100, 116));
        let same = recorded.clone();
        assert_eq!(require_recorded_source(Some(&recorded), &same), Ok(()));
        assert!(require_recorded_source(Some(&recorded), &another).is_err());
        assert!(require_recorded_source(None, &same).is_err());
    }

    #[test]
    fn disabling_read_through_keeps_the_original_placed_copy_wait() {
        let placed = Does::Placed {
            dst: 200,
            src: 100,
            len: 16,
            from_cpu: false,
        };
        let mut behind = Behind::default();
        assert_eq!(
            super::plan(&[placed, fill(200, 4, true)], 2, true, false, &mut behind),
            Err(BEHIND_PLACED),
        );
        assert_eq!(behind.steps, Some((0, 1)));
    }

    #[test]
    fn placed_redirect_regression_cases() {
        let placed = Does::Placed {
            dst: 2000,
            src: 3000,
            len: 64,
            from_cpu: false,
        };
        let fill_mid = fill(2016, 16, true);
        let expect_refused = |does: &[Does], label: &str| {
            let mut behind = None;
            assert_eq!(
                plan(does, 2, true, &mut behind),
                Err(BEHIND_PLACED),
                "{label}"
            );
            assert!(behind.is_some(), "{label}: missing behind pair");
        };

        // Partial overlaps: leading edge, trailing edge, and fill wider than the placed copy.
        expect_refused(&[placed, fill(1992, 16, true)], "leading partial overlap");
        expect_refused(&[placed, fill(2056, 16, true)], "trailing partial overlap");
        expect_refused(
            &[placed, fill(1992, 80, true)],
            "fill wider than placed copy",
        );

        // Later buffer copy covering the full fill (exact and wider): refused.
        expect_refused(
            &[placed, copy(2016, 5000, 16, false), fill_mid],
            "later exact buffer copy covers fill",
        );
        expect_refused(
            &[placed, copy(2000, 5000, 64, false), fill_mid],
            "later wide buffer copy covers fill",
        );

        // Later shader write covering the full fill (exact and wider): refused.
        expect_refused(
            &[
                placed,
                Does::GpuWrite {
                    from: 2016,
                    to: 2032,
                },
                fill_mid,
            ],
            "later exact gpu write covers fill",
        );
        expect_refused(
            &[
                placed,
                Does::GpuWrite {
                    from: 2000,
                    to: 2064,
                },
                fill_mid,
            ],
            "later wide gpu write covers fill",
        );

        // Later card-sourced placed copy covering the full fill: redirects to the newer source, not the older one.
        let newer_exact = Does::Placed {
            dst: 2016,
            src: 4000,
            len: 16,
            from_cpu: false,
        };
        assert_eq!(
            plan(&[placed, newer_exact, fill_mid], 2, true, &mut None),
            Ok(vec![Planned {
                index: 2,
                level: 0,
                redirect: Some(Redirect {
                    address: 4000,
                    placed: 1
                })
            }])
        );
        let newer_wide = Does::Placed {
            dst: 2000,
            src: 4000,
            len: 64,
            from_cpu: false,
        };
        assert_eq!(
            plan(&[placed, newer_wide, fill_mid], 2, true, &mut None),
            Ok(vec![Planned {
                index: 2,
                level: 0,
                redirect: Some(Redirect {
                    address: 4016,
                    placed: 1
                })
            }])
        );

        // Later placed copy covering the full fill whose source is invalid (CPU-sourced or written earlier): refused.
        let newer_cpu = Does::Placed {
            dst: 2000,
            src: 4000,
            len: 64,
            from_cpu: true,
        };
        expect_refused(
            &[placed, newer_cpu, fill_mid],
            "later cpu-sourced placed copy covers fill",
        );
        expect_refused(
            &[
                Does::GpuWrite {
                    from: 4000,
                    to: 4064,
                },
                placed,
                newer_wide,
                fill_mid,
            ],
            "later placed copy covers fill but its source was written earlier",
        );
        let chain_for_newer = Does::Placed {
            dst: 4000,
            src: 6000,
            len: 64,
            from_cpu: false,
        };
        expect_refused(
            &[chain_for_newer, placed, newer_wide, fill_mid],
            "later placed copy covers fill but is chained to an earlier placed copy",
        );

        // Earlier write invalidating `placed`'s source slice for the fill range: refused.
        expect_refused(
            &[
                Does::GpuWrite {
                    from: 3016,
                    to: 3032,
                },
                placed,
                fill_mid,
            ],
            "earlier gpu write invalidates redirected source",
        );
        expect_refused(
            &[copy(3016, 5000, 16, false), placed, fill_mid],
            "earlier buffer copy invalidates redirected source",
        );
        // Earlier write to `placed`'s source outside the redirected slice: conservatively refused.
        expect_refused(
            &[
                Does::GpuWrite {
                    from: 3000,
                    to: 3008,
                },
                placed,
                fill_mid,
            ],
            "earlier gpu write to placed source outside fill slice",
        );

        // Split cover: a partial later `Placed` plus a `GpuWrite` covering the rest (either order): refused.
        let newer_left = Does::Placed {
            dst: 2016,
            src: 4000,
            len: 8,
            from_cpu: false,
        };
        let gpu_right = Does::GpuWrite {
            from: 2024,
            to: 2032,
        };
        expect_refused(
            &[placed, newer_left, gpu_right, fill_mid],
            "split cover: partial placed then gpu write",
        );
        expect_refused(
            &[placed, gpu_right, newer_left, fill_mid],
            "split cover: gpu write then partial placed",
        );

        // Later `Placed` (after `placed`) writing `placed`'s source: allowed because the front list reads first.
        let later_writes_src = Does::Placed {
            dst: 3000,
            src: 5000,
            len: 64,
            from_cpu: false,
        };
        assert_eq!(
            plan(&[placed, later_writes_src, fill_mid], 2, true, &mut None),
            Ok(vec![Planned {
                index: 2,
                level: 0,
                redirect: Some(Redirect {
                    address: 3016,
                    placed: 0
                })
            }])
        );

        // Self-overlapping `Placed`: standalone redirect reads pre-copy source;
        // with the `GpuWrite(dst)` that `place_copy` declares ahead of it, refused.
        let self_overlap = Does::Placed {
            dst: 2000,
            src: 2016,
            len: 64,
            from_cpu: false,
        };
        assert_eq!(
            plan(&[self_overlap, fill(2000, 16, true)], 2, true, &mut None),
            Ok(vec![Planned {
                index: 1,
                level: 0,
                redirect: Some(Redirect {
                    address: 2016,
                    placed: 0
                })
            }])
        );
        expect_refused(
            &[
                Does::GpuWrite {
                    from: 2000,
                    to: 2064,
                },
                self_overlap,
                fill(2000, 16, true),
            ],
            "self-overlapping placed copy preceded by declared dst gpu write",
        );
    }

    #[test]
    fn placed_redirects_match_sequential_order() {
        let mut seed = 98765u32;
        let mut random = move |n: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 16) % n
        };
        let (mut redirected_cases, mut refused) = (0, 0);
        for case in 0..8000u32 {
            let does: Vec<Does> = (0..2 + random(7))
                .map(|_| {
                    let (a, b, len) = (
                        random(40) as usize,
                        random(40) as usize,
                        1 + random(8) as usize,
                    );
                    match random(7) {
                        0..2 => Does::Placed {
                            dst: a,
                            src: b,
                            len,
                            from_cpu: random(5) == 0,
                        },
                        2..4 => fill(a, len, random(2) == 0),
                        4 => copy(a, b, len, random(3) == 0),
                        5 => Does::GpuWrite {
                            from: a,
                            to: a + len,
                        },
                        _ => Does::Read {
                            from: a,
                            to: a + len,
                            asked: false,
                        },
                    }
                })
                .collect();
            let Ok(chosen) = plan(&does, 2, true, &mut None) else {
                refused += 1;
                continue;
            };
            if chosen.iter().any(|p| p.redirect.is_some()) {
                redirected_cases += 1;
            }
            let start: Vec<u32> = (0..64).collect();
            // Sequential execution: what each step reads (with shaders writing unique words).
            let mut seq = start.clone();
            let mut wanted: Vec<Option<Vec<u32>>> = Vec::new();
            for (step_idx, d) in does.iter().enumerate() {
                match *d {
                    Does::Copy { dst, src, len, .. } => {
                        wanted.push(Some(seq[src..src + len].to_vec()));
                        seq.copy_within(src..src + len, dst);
                    }
                    Does::Placed { dst, src, len, .. } => {
                        wanted.push(None);
                        seq.copy_within(src..src + len, dst);
                    }
                    Does::GpuWrite { from, to } => {
                        wanted.push(None);
                        for (off, slot) in seq[from..to].iter_mut().enumerate() {
                            *slot =
                                0x1000_0000 ^ (case << 12) ^ ((step_idx as u32) << 6) ^ off as u32;
                        }
                    }
                    Does::Fill { src, len, .. } => wanted.push(Some(seq[src..src + len].to_vec())),
                    Does::Read { from, to, .. } => wanted.push(Some(seq[from..to].to_vec())),
                    _ => wanted.push(None),
                }
            }
            // Host execution: untaken CPU copies first, then front list (card steps
            // level by level with redirects), then placed copies and shaders at their places.
            let mut mem = start.clone();
            let is_taken = |i: usize| chosen.iter().any(|p| p.index == i);
            for (i, d) in does.iter().enumerate() {
                if !is_taken(i)
                    && let Does::Copy { dst, src, len, .. } = *d
                {
                    mem.copy_within(src..src + len, dst);
                }
            }
            // Verify every redirected fill reads exact sequential bytes (even in
            // the presence of arbitrary `GpuWrite`s), and every taken step does
            // when the sequence has no `GpuWrite`s.
            let has_gpu_write = does.iter().any(|d| matches!(d, Does::GpuWrite { .. }));
            for level in 0..=chosen.iter().map(|p| p.level).max().unwrap_or(0) {
                let before = mem.clone();
                for &Planned {
                    index, redirect, ..
                } in chosen.iter().filter(|p| p.level == level)
                {
                    let ((src, end), (dst, _)) = reads_writes(&does[index]).unwrap();
                    let read_src = redirect.map_or(src, |redirect| redirect.address);
                    let len = end - src;
                    if redirect.is_some() || !has_gpu_write {
                        assert_eq!(
                            before[read_src..read_src + len],
                            wanted[index].as_deref().unwrap()[..],
                            "step {index} of {does:?}: {chosen:?}"
                        );
                    }
                    if matches!(does[index], Does::Copy { .. }) {
                        mem[dst..dst + len].copy_from_slice(&before[read_src..read_src + len]);
                    }
                }
            }
        }
        assert!(
            redirected_cases > 50 && refused > 50,
            "{redirected_cases} {refused}"
        );
    }
}
