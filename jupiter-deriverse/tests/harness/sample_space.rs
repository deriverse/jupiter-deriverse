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
