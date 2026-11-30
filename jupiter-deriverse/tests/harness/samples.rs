#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SampleSpaceRule {
    pub step: u64,
    pub len: usize,
}

impl SampleSpaceRule {
    pub const fn new(step: u64, len: usize) -> Self {
        Self { step, len }
    }
}

impl From<[u64; 2]> for SampleSpaceRule {
    fn from([step, len]: [u64; 2]) -> Self {
        Self {
            step,
            len: len as usize,
        }
    }
}

#[derive(Clone, Debug)]
pub struct SampleSpace {
    pub start: u64,
    pub end: u64,
    pub rules: Vec<SampleSpaceRule>,
}

impl SampleSpace {
    pub fn new(start: u64, end: u64) -> Self {
        Self {
            start,
            end,
            rules: Vec::new(),
        }
    }

    pub fn from_rules<R>(rules: impl IntoIterator<Item = R>, start: u64, end: u64) -> Self
    where
        R: Into<SampleSpaceRule>,
    {
        Self {
            start,
            end,
            rules: rules.into_iter().map(Into::into).collect(),
        }
    }

    pub fn add_rule(&mut self, step: u64, len: usize) -> &mut Self {
        self.rules.push(SampleSpaceRule::new(step, len));

        self
    }

    pub fn iter(&self) -> Samples<'_> {
        Samples {
            rules: &self.rules,
            rule: 0,
            remaining: self.rules.first().map_or(0, |rule| rule.len),
            current: None,
            start: self.start,
            end: self.end,
            done: false,
        }
    }

    pub fn declared_len(&self) -> usize {
        1 + self.rules.iter().map(|rule| rule.len).sum::<usize>()
    }
}

impl<'a> IntoIterator for &'a SampleSpace {
    type Item = u64;
    type IntoIter = Samples<'a>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

pub struct Samples<'a> {
    rules: &'a [SampleSpaceRule],
    rule: usize,
    remaining: usize,
    current: Option<u64>,
    start: u64,
    end: u64,
    done: bool,
}

impl Iterator for Samples<'_> {
    type Item = u64;

    fn next(&mut self) -> Option<u64> {
        if self.done {
            return None;
        }

        let Some(previous) = self.current else {
            if self.start > self.end {
                return self.finish();
            }

            self.current = Some(self.start);

            return Some(self.start);
        };

        while self.remaining == 0 {
            self.rule += 1;

            match self.rules.get(self.rule) {
                Some(rule) => self.remaining = rule.len,
                None => return self.finish(),
            }
        }

        let Some(value) = previous.checked_add(self.rules[self.rule].step) else {
            return self.finish();
        };

        if value > self.end {
            return self.finish();
        }

        self.remaining -= 1;
        self.current = Some(value);

        Some(value)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        if self.done {
            return (0, Some(0));
        }

        let pending_start = usize::from(self.current.is_none());

        let upper = self
            .rules
            .get(self.rule + 1..)
            .unwrap_or_default()
            .iter()
            .map(|rule| rule.len)
            .try_fold(self.remaining + pending_start, |total, len| {
                total.checked_add(len)
            });

        (0, upper)
    }
}

impl Samples<'_> {
    fn finish(&mut self) -> Option<u64> {
        self.done = true;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect(rules: &[[u64; 2]], start: u64, end: u64) -> Vec<u64> {
        SampleSpace::from_rules(rules.iter().copied(), start, end)
            .iter()
            .collect()
    }

    #[test]
    fn matches_the_worked_example() {
        assert_eq!(collect(&[[1, 4], [5, 2]], 0, 10), [0, 1, 2, 3, 4, 9]);
    }

    #[test]
    fn end_is_what_cuts_it() {
        assert_eq!(collect(&[[1, 4], [5, 2]], 0, 20), [0, 1, 2, 3, 4, 9, 14]);
        assert_eq!(collect(&[[1, 4], [5, 2]], 0, 14), [0, 1, 2, 3, 4, 9, 14]);
        assert_eq!(collect(&[[1, 4], [5, 2]], 0, 13), [0, 1, 2, 3, 4, 9]);
    }

    #[test]
    fn end_is_inclusive() {
        assert_eq!(collect(&[[1, 3]], 0, 3), [0, 1, 2, 3]);
        assert_eq!(collect(&[[1, 3]], 0, 2), [0, 1, 2]);
    }

    #[test]
    fn len_counts_gaps_not_values() {
        assert_eq!(collect(&[[10, 3]], 7, 100), [7, 17, 27, 37]);
        assert_eq!(collect(&[[1, 2], [100, 1]], 5, 1_000), [5, 6, 7, 107]);
    }

    #[test]
    fn a_start_past_the_end_yields_nothing() {
        assert!(collect(&[[1, 4]], 11, 10).is_empty());
    }

    #[test]
    fn zero_lens_are_skipped() {
        assert_eq!(collect(&[[1, 0], [2, 3]], 0, 100), [0, 2, 4, 6]);
        assert_eq!(
            collect(&[[1, 2], [7, 0], [10, 2]], 0, 100),
            [0, 1, 2, 12, 22],
        );
    }

    /// `start` belongs to no rule, so it is emitted with no rules at all.
    #[test]
    fn no_rules_yields_only_the_start() {
        assert_eq!(collect(&[], 4, 10), [4]);
    }

    /// Legal, unlike the modulo in the original `invariant`.
    #[test]
    fn a_zero_step_repeats_the_value() {
        assert_eq!(collect(&[[0, 3]], 5, 10), [5, 5, 5, 5]);
    }

    #[test]
    fn running_off_u64_ends_the_space() {
        // The top of the range is reachable...
        assert_eq!(collect(&[[u64::MAX, 4]], 0, u64::MAX), [0, u64::MAX]);

        // ...but a step that would wrap past it ends the space instead.
        assert_eq!(collect(&[[u64::MAX, 4]], 1, u64::MAX), [1]);
    }

    #[test]
    fn the_builder_matches_the_literal_rules() {
        let mut built = SampleSpace::new(0, 10);
        built.add_rule(1, 4).add_rule(5, 2);

        let literal = SampleSpace::from_rules([[1, 4], [5, 2]], 0, 10);

        assert_eq!(built.rules, literal.rules);
        assert_eq!(
            built.iter().collect::<Vec<_>>(),
            literal.iter().collect::<Vec<_>>(),
        );
    }

    #[test]
    fn size_hint_bounds_the_rules_without_exceeding_them() {
        let space = SampleSpace::from_rules([[1, 4], [5, 2]], 0, 10);
        let mut samples = space.iter();

        // `start` plus six steps, one of which `end` cuts.
        assert_eq!(space.declared_len(), 7);
        assert_eq!(samples.size_hint(), (0, Some(7)));

        assert_eq!(samples.by_ref().count(), 6);
        assert_eq!(samples.size_hint(), (0, Some(0)));
    }

    /// The shape the fuzz will use: tight around the boundaries, coarse across
    /// the tail.
    #[test]
    fn a_realistic_space_is_monotone_and_in_range() {
        let space =
            SampleSpace::from_rules([[1, 1_000], [1_000, 500], [1_000_000, 100]], 0, 10_000_000);

        let samples: Vec<u64> = space.iter().collect();

        // The rules describe 1,601 values, but `end` cuts the last rule from
        // 100 steps to 9: 501,000 + 9 * 1e6 fits, the tenth would not.
        assert_eq!(space.declared_len(), 1_601);
        assert_eq!(samples.len(), 1_510);
        assert_eq!(samples[0], 0);
        assert_eq!(samples[1_000], 1_000);
        assert_eq!(samples[1_001], 2_000);
        assert_eq!(samples[1_500], 501_000);
        assert_eq!(*samples.last().unwrap(), 9_501_000);
        assert!(samples.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(samples.iter().all(|&amount| amount <= 10_000_000));
    }
}
