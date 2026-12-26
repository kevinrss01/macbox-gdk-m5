//! Page numbers for a batch of texture uploads. The full changed sets stay
//! available for copying even when only some pages can be guarded again.

use std::ops::Range;

/// Indices into one shared vector. Keep no slices across vector growth.
pub(super) struct Request {
    pub from: usize,
    pub to: usize,
    all: Range<usize>,
    whole: Range<usize>,
    filtered: Option<Vec<usize>>,
}

impl Request {
    /// Append the sorted changed pages intersecting [from, to), clipped to
    /// the tracker's [start, end). At most the two boundary pages can be
    /// partly covered. A short page at a tracker edge can still be whole.
    pub fn append<const PAGE: usize>(
        batch: &mut Vec<usize>,
        pages: impl Iterator<Item = usize>,
        start: usize,
        end: usize,
        from: usize,
        to: usize,
    ) -> Self {
        let first = batch.len();
        batch.extend(pages);
        let all = first..batch.len();
        let mut whole = all.clone();
        if !whole.is_empty() && (batch[first] * PAGE).max(start) < from {
            whole.start += 1;
        }
        if !whole.is_empty() && ((batch[whole.end - 1] + 1) * PAGE).min(end) > to {
            whole.end -= 1;
        }
        Self {
            from,
            to,
            all,
            whole,
            filtered: None,
        }
    }

    pub fn pages<'a>(&self, batch: &'a [usize]) -> &'a [usize] {
        &batch[self.all.clone()]
    }

    pub fn whole<'a>(&'a self, batch: &'a [usize]) -> &'a [usize] {
        self.filtered
            .as_deref()
            .unwrap_or_else(|| &batch[self.whole.clone()])
    }

    pub fn replace_whole(&mut self, filtered: Vec<usize>) {
        self.filtered = Some(filtered);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipped_and_sparse_requests_match_the_page_filter() {
        const P: usize = 8;
        let mut batch = Vec::new();
        for start in [0, 3, 7] {
            for end in [25, 30, 32] {
                for from in start..=end {
                    for to in from..=end {
                        for mask in 0..16 {
                            batch.clear();
                            let dirty = (0..4).filter(|p| mask & (1 << p) != 0);
                            let pages: Vec<_> = dirty
                                .filter(|&p| from < to && p * P < to && (p + 1) * P > from)
                                .collect();
                            let r = Request::append::<P>(
                                &mut batch,
                                pages.iter().copied(),
                                start,
                                end,
                                from,
                                to,
                            );
                            let expected: Vec<_> = pages
                                .iter()
                                .copied()
                                .filter(|&p| {
                                    (p * P).max(start) >= from && ((p + 1) * P).min(end) <= to
                                })
                                .collect();
                            assert_eq!((r.from, r.to), (from, to));
                            assert_eq!(r.pages(&batch), pages);
                            assert_eq!(r.whole(&batch), expected);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn filtering_overlapping_trackers_does_not_change_the_copy_set() {
        let mut batch = Vec::new();
        let mut a = Request::append::<8>(&mut batch, 1..4, 8, 32, 8, 32);
        let b = Request::append::<8>(&mut batch, 1..4, 8, 32, 9, 31);
        let empty = Request::append::<8>(&mut batch, 0..0, 8, 32, 40, 32);
        a.replace_whole(vec![1, 3]);
        batch.extend(4..1024);
        assert_eq!(a.pages(&batch), [1, 2, 3]);
        assert_eq!(a.whole(&batch), [1, 3]);
        assert_eq!(b.pages(&batch), [1, 2, 3]);
        assert_eq!(b.whole(&batch), [2]);
        assert!(empty.whole(&batch).is_empty());
        a.replace_whole(vec![]);
        assert!(a.whole(&batch).is_empty());
        assert_eq!(a.pages(&batch), [1, 2, 3]);
    }
}
