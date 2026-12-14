//! Bit constraints are independent of architectural definedness. A missing
//! set denotes all values compatible with the masks.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Bits {
    pub zero: u64,
    pub one: u64,
    values: Option<Vec<u64>>,
}

pub(crate) fn mask(width: u32) -> u64 {
    u64::MAX.checked_shr(64 - width).unwrap_or(0)
}

impl Bits {
    pub fn constant(width: u32, x: u64) -> Self {
        let m = mask(width);
        Self {
            zero: !x & m,
            one: x & m,
            values: Some(vec![x & m]),
        }
    }
    pub fn join(&self, b: &Self) -> Self {
        let values = self
            .values
            .as_ref()
            .zip(b.values.as_ref())
            .and_then(|(a, b)| {
                let mut v = a.clone();
                for x in b {
                    if !v.contains(x) {
                        v.push(*x);
                    }
                }
                (v.len() <= 4).then_some(v)
            });
        Self {
            zero: self.zero & b.zero,
            one: self.one & b.one,
            values,
        }
    }
    pub fn disjoint(&self, b: &Self) -> bool {
        self.zero & b.one != 0
            || self.one & b.zero != 0
            || self
                .values
                .as_ref()
                .zip(b.values.as_ref())
                .is_some_and(|(x, y)| x.iter().all(|v| !y.contains(v)))
    }
    pub fn and(&self, b: &Self) -> Self {
        Self {
            zero: self.zero | b.zero,
            one: self.one & b.one,
            values: None,
        }
    }
    pub fn or(&self, b: &Self) -> Self {
        Self {
            zero: self.zero & b.zero,
            one: self.one | b.one,
            values: None,
        }
    }
    pub fn xor(&self, b: &Self) -> Self {
        Self {
            zero: (self.zero & b.zero) | (self.one & b.one),
            one: (self.one & b.zero) | (self.zero & b.one),
            values: None,
        }
    }
    pub fn not(&self) -> Self {
        Self {
            zero: self.one,
            one: self.zero,
            values: None,
        }
    }
    pub fn slice(&self, lo: u32, width: u32) -> Self {
        let cut = |v: u64| v.checked_shr(lo).unwrap_or(0) & mask(width);
        Self {
            zero: cut(self.zero),
            one: cut(self.one),
            values: self
                .values
                .as_ref()
                .map(|xs| xs.iter().copied().map(cut).collect()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exhaustive_four_bits() {
        let all: Vec<_> = (0..16)
            .flat_map(|zero| {
                (0..16)
                    .filter(move |one| one & zero == 0)
                    .map(move |one| Bits {
                        one,
                        zero,
                        values: None,
                    })
            })
            .collect();
        let accepts = |a: &Bits, v: u64| v & a.zero == 0 && v & a.one == a.one;
        for a in &all {
            for b in &all {
                for x in (0..16).filter(|&x| accepts(a, x)) {
                    for y in (0..16).filter(|&y| accepts(b, y)) {
                        assert!(
                            accepts(&a.and(b), x & y)
                                && accepts(&a.or(b), x | y)
                                && accepts(&a.xor(b), x ^ y)
                        );
                        assert!(
                            accepts(&a.not(), !x & 15) && accepts(&a.slice(1, 2), (x >> 1) & 3)
                        );
                        assert!(accepts(&a.join(b), x) && accepts(&a.join(b), y));
                        assert!(!a.disjoint(b) || x != y);
                    }
                }
            }
        }
    }
    #[test]
    fn bounded_sets_and_masked_inputs() {
        let c = |x| Bits::constant(32, x);
        let choices = c(32).join(&c(64));
        assert!(choices.disjoint(&c(96)));
        let overflow = choices.join(&c(1)).join(&c(2)).join(&c(4));
        assert!(!overflow.disjoint(&c(96)));
        assert_eq!(Bits::default().and(&c(15)).and(&c(128)).zero, 0xffffffff);
    }
}
