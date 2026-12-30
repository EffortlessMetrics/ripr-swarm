//! #21660, #21662, #21671, #21686, #21788, #21789, #21819, #21900, #21946, #22839,
//! #22869, #22892, #22920: an exact check kept `exposed` where both versions return one value as
//! soon as the changed function took an enum, an array, a `Box`, a trait object, a
//! 128-bit number, a `Duration` or a type parameter, looped, asserted, called a
//! method of its type, left early with `?`, or declared a constant or a function of
//! its own.
//!
//! Each row is one changed line (`«old|new»`) with two tests. `cargo test` ran
//! both on both versions when the table was written: the first test passes on
//! both, and the second fails on the old one and has to keep its credit.

use serde_json::Value;
use std::path::Path;
use std::process::Command;

const KIND: &str = "#[derive(Debug, Clone, Copy, PartialEq)]\npub enum Kind {\n    Low,\n    High,\n    Set(i32),\n    Wide { by: i32 },\n}\n";
const PAIR: &str = "#[derive(Debug, Clone, PartialEq, Default)]\npub struct Pair {\n    pub a: i32,\n    pub b: i32,\n}\n";

const USES: &str = "use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};";

/// The items before the owner `F`, its text, the test that sees no
/// change and the one that does.
type Row = (&'static str, &'static str, &'static str, &'static str);

const ROWS: &[Row] = &[
    // Enums.
    (
        KIND,
        "pub fn F(kind: Kind, n: i32) -> i32 {
    let start = match kind {
        Kind::Low => n,
        Kind::Set(by) if by > n => by,
        Kind::Wide { by } => by - n,
        _ => 1,
    };
    start «*|+» 2
}",
        "assert_eq!(F(Kind::Low, 2), 4);",
        "assert_eq!(F(Kind::Set(3), 1), 5);",
    ),
    (
        KIND,
        "pub fn F(kind: Kind) -> i32 {
    let by = if let Kind::Set(by) = kind { by } else { 1 };
    by «*|+» 2
}",
        "assert_eq!(F(Kind::Set(2)), 4);",
        "assert_eq!(F(Kind::Set(3)), 5);",
    ),
    (
        KIND,
        "pub fn F(kind: Kind, n: i32) -> i32 {
    let by = if kind == Kind::High { 3 } else { 2 };
    n «*|+» by
}",
        "assert_eq!(F(Kind::Low, 2), 4);",
        "assert_eq!(F(Kind::Low, 3), 5);",
    ),
    (
        KIND,
        "pub fn F(n: i32) -> Kind {
    Kind::Set(n «*|+» 2)
}",
        "assert!(matches!(F(2), Kind::Set(4)));",
        "assert!(matches!(F(3), Kind::Set(5)));",
    ),
    (
        KIND,
        "pub fn F(n: i32) -> Kind {
    if n «>|>=» 5 { Kind::High } else { Kind::Low }
}",
        "assert_eq!(F(9), Kind::High);",
        "assert_eq!(F(5), Kind::High);",
    ),
    (
        KIND,
        "impl Kind {
    pub fn F(self, n: i32) -> i32 {
        match self {
            Self::Low | Self::High => n «*|+» 2,
            _ => 0,
        }
    }
}",
        "assert_eq!(Kind::Low.F(2), 4);",
        "assert_eq!(Kind::Low.F(3), 5);",
    ),
    (
        "#[derive(Clone, Copy)]\npub enum Step {\n    One = 1,\n    Two,\n}\n",
        "pub fn F(step: Step) -> i32 {
    step as i32 «*|+» 2
}",
        "assert_eq!(F(Step::Two), 4);",
        "assert_eq!(F(Step::One), 3);",
    ),
    // Arrays, slices and tuples.
    (
        "",
        "pub fn F(all: [i32; 3]) -> i32 {
    all[«0|2»]
}",
        "assert_eq!(F([1, 2, 1]), 1);",
        "assert_eq!(F([1, 1, 2]), 2);",
    ),
    (
        "",
        "pub fn F<const N: usize>(all: [i32; N]) -> usize {
    all.len() «*|+» N
}",
        "assert_eq!(F([7, 7]), 4);",
        "assert_eq!(F([7]), 2);",
    ),
    (
        "",
        "pub fn F(all: &[i32]) -> i32 {
    let start = match all {
        [] => 0,
        [only] => *only,
        [first, .., last] => first - last,
    };
    start «*|+» 2
}",
        "assert_eq!(F(&[2]), 4);",
        "assert_eq!(F(&[4, 9, 1]), 5);",
    ),
    (
        "",
        "pub fn F(pair: (i32, i32)) -> i32 {
    let (a, b) = pair;
    a «*|+» b
}",
        "assert_eq!(F((2, 2)), 4);",
        "assert_eq!(F((2, 3)), 5);",
    ),
    // Boxes, references and type parameters.
    (
        "",
        "pub fn F(held: Box<i32>) -> i32 {
    *held «*|+» 2
}",
        "assert_eq!(F(Box::new(2)), 4);",
        "assert_eq!(F(Box::new(3)), 5);",
    ),
    (
        "",
        "pub fn F(held: &i32) -> i32 {
    *held «*|+» 2
}",
        "assert_eq!(F(&2), 4);",
        "assert_eq!(F(&3), 5);",
    ),
    (
        "",
        "pub fn F<T: Clone>(all: &[T]) -> usize {
    all.len() «*|+» 2
}",
        "assert_eq!(F(&[1, 2]), 4);",
        "assert_eq!(F(&[1, 2, 3]), 5);",
    ),
    (
        "",
        "pub fn F<S>(text: S) -> usize
where
    S: AsRef<str>,
{
    text.as_ref().len() «*|+» 2
}",
        "assert_eq!(F(\"ab\"), 4);",
        "assert_eq!(F(\"abc\"), 5);",
    ),
    (
        "pub struct Name<'a> {\n    pub text: &'a str,\n}\n",
        "impl<'a> Name<'a> {
    pub fn F(&self) -> &'a str {
        self.text.«trim|trim_start»()
    }
}",
        "assert_eq!(Name { text: \"a\" }.F(), \"a\");",
        "assert_eq!(Name { text: \"a \" }.F(), \"a \");",
    ),
    // Structs over a base.
    (
        PAIR,
        "pub fn F(n: i32) -> Pair {
    Pair { a: n «*|+» 2, ..Default::default() }
}",
        "assert_eq!(F(2), Pair { a: 4, b: 0 });",
        "assert_eq!(F(3), Pair { a: 5, b: 0 });",
    ),
    (
        PAIR,
        "impl Pair {
    pub fn F(self, n: i32) -> Self {
        Pair { a: n «*|+» 2, ..self }
    }
}",
        "assert_eq!(Pair { a: 1, b: 1 }.F(2), Pair { a: 4, b: 1 });",
        "assert_eq!(Pair { a: 1, b: 1 }.F(3), Pair { a: 5, b: 1 });",
    ),
    // Statements.
    (
        "",
        "pub fn F(n: i32) -> i32 {
    assert!(n > 0, \"n is {n}\");
    println!(\"{n}\");
    n «*|+» 2
}",
        "assert_eq!(F(2), 4);",
        "assert_eq!(F(3), 5);",
    ),
    (
        "",
        "pub fn F(n: i32) -> i32 {
    const STEP: i32 = 2;
    n «*|+» STEP
}",
        "assert_eq!(F(2), 4);",
        "assert_eq!(F(3), 5);",
    ),
    (
        "",
        "pub fn F(n: i32) -> i32 {
    fn next(n: i32) -> i32 {
        n + 1
    }
    next(n) «*|+» 2
}",
        "assert_eq!(F(1), 4);",
        "assert_eq!(F(2), 5);",
    ),
    (
        "",
        "pub fn F(all: &[Option<i32>]) -> i32 {
    let mut total = 0;
    for given in all {
        let Some(n) = given else {
            break;
        };
        total += n;
    }
    total «*|+» 2
}",
        "assert_eq!(F(&[Some(2), None, Some(1)]), 4);",
        "assert_eq!(F(&[Some(3)]), 5);",
    ),
    (
        "",
        "pub fn F(all: &[i32]) -> i32 {
    let mut total = 0;
    for n in all {
        if *n > 5 {
            continue;
        }
        total += n;
    }
    total «*|+» 2
}",
        "assert_eq!(F(&[2, 9]), 4);",
        "assert_eq!(F(&[3, 9]), 5);",
    ),
    (
        "",
        "pub fn F(n: i32) -> i32 {
    let mut total = 1;
    for step in 0..n {
        total += step;
    }
    total «*|+» 2
}",
        "assert_eq!(F(2), 4);",
        "assert_eq!(F(3), 6);",
    ),
    (
        "",
        "pub fn F(n: i32) -> i32 {
    let mut left = n;
    let mut turns = 0;
    while left > 3 {
        left -= 3;
        turns += 1;
    }
    turns «*|+» 2
}",
        "assert_eq!(F(9), 4);",
        "assert_eq!(F(4), 3);",
    ),
    // #21900: `Err` here is the name of an associated type only.
    (
        "pub struct Count(pub i32);
impl std::str::FromStr for Count {
    type Err = String;
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        text.parse().map(Self).map_err(|_| text.to_string())
    }
}
",
        "pub fn F(n: i32) -> Result<i32, String> {
    if n > 90 {
        return Err(String::new());
    }
    Ok(n «*|+» 2)
}",
        "assert_eq!(F(2), Ok(4));",
        "assert_eq!(F(3), Ok(5));",
    ),
    // #21819: `f` is also the name of a parameter of `fmt`.
    (
        "pub struct Shown;\nimpl std::fmt::Display for Shown {\n    fn fmt(&self, F: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {\n        write!(F, \"-\")\n    }\n}\n",
        "pub fn F(n: i32) -> i32 {
    n «*|+» 2
}",
        "assert_eq!(F(2), 4);",
        "assert_eq!(F(3), 5);",
    ),
    // Values of the standard library.
    (
        "",
        "pub fn F(n: u32) -> u32 {
    n.«count_ones|leading_zeros»()
}",
        "assert_eq!(F(0xffff), 16);",
        "assert_eq!(F(1), 31);",
    ),
    (
        "",
        "pub fn F(n: i32) -> Option<u8> {
    «u8::try_from(n).ok()|Some(n as u8)»
}",
        "assert_eq!(F(3), Some(3));",
        "assert_eq!(F(256), Some(0));",
    ),
    (
        "",
        "pub fn F(text: &str) -> Option<u32> {
    u32::from_str_radix(text, «8|16»).ok()
}",
        "assert_eq!(F(\"7\"), Some(7));",
        "assert_eq!(F(\"10\"), Some(16));",
    ),
    (
        "use std::time::Duration;",
        "pub fn F(n: u64) -> Duration {
    Duration::«from_secs|from_millis»(n)
}",
        "assert_eq!(F(0), Duration::ZERO);",
        "assert_eq!(F(1), Duration::from_millis(1));",
    ),
    (
        "",
        "pub fn F(all: &[Option<i32>]) -> i32 {
    all.iter().flatten().sum::<i32>() «*|+» 2
}",
        "assert_eq!(F(&[Some(1), None, Some(1)]), 4);",
        "assert_eq!(F(&[Some(3), None]), 5);",
    ),
    (
        "",
        "pub fn F(all: &[i32]) -> i32 {
    let (left, right) = all.split_at(1);
    left[0] «*|+» right[0]
}",
        "assert_eq!(F(&[2, 2]), 4);",
        "assert_eq!(F(&[3, 2]), 5);",
    ),
    (
        "",
        "pub fn F(text: &str) -> String {
    text.chars()«.rev()|.skip(0)».collect()
}",
        "assert_eq!(F(\"aba\"), \"aba\");",
        "assert_eq!(F(\"ab\"), \"ab\");",
    ),
    (
        "",
        "pub fn F(text: &str) -> Vec<&str> {
    text.«splitn|rsplitn»(2, ',').collect()
}",
        "assert_eq!(F(\"a\"), [\"a\"]);",
        "assert_eq!(F(\"a,b\"), [\"b\", \"a\"]);",
    ),
    (
        "",
        "pub fn F(a: f64) -> f64 {
    a.«powi(3)|powi(2)»
}",
        "assert_eq!(F(1.0), 1.0);",
        "assert_eq!(F(2.0), 4.0);",
    ),
    (
        "",
        "pub fn F(a: f64) -> f64 {
    a.sqrt() «*|+» 2.0
}",
        "assert_eq!(F(4.0), 4.0);",
        "assert_eq!(F(9.0), 5.0);",
    ),
    (
        "",
        "pub fn F(a: u32, b: u32) -> u32 {
    let apart = a.abs_diff(b);
    apart «*|+» 2
}",
        "assert_eq!(F(3, 5), 4);",
        "assert_eq!(F(3, 6), 5);",
    ),
    (
        "use std::cmp::Ordering;",
        "pub fn F(a: i32, b: i32) -> i32 {
    let by = match a.cmp(&b) {
        Ordering::Less => 2,
        Ordering::Equal => 3,
        Ordering::Greater => 1,
    };
    a «*|+» by
}",
        "assert_eq!(F(2, 3), 4);",
        "assert_eq!(F(3, 4), 5);",
    ),
    (
        "",
        "pub fn F(text: &str) -> i32 {
    let n = text.parse::<i32>().unwrap_or(0);
    n «*|+» 2
}",
        "assert_eq!(F(\"2\"), 4);",
        "assert_eq!(F(\"3\"), 5);",
    ),
    (
        "",
        "pub fn F(all: &[i32]) -> i32 {
    let sum = all.iter().fold(0, |sum, n| sum + n);
    sum «*|+» 2
}",
        "assert_eq!(F(&[1, 1]), 4);",
        "assert_eq!(F(&[1, 2]), 5);",
    ),
    (
        "",
        "pub fn F(all: &[i32]) -> usize {
    let later: Vec<i32> = all
        .iter()
        .enumerate()
        .filter_map(|(at, n)| (at > 0).then(|| n + 1))
        .collect();
    later.len() «*|+» 2
}",
        "assert_eq!(F(&[7, 1, 1]), 4);",
        "assert_eq!(F(&[7, 1, 1, 1]), 5);",
    ),
    (
        "",
        "pub fn F(all: &[i32]) -> i32 {
    let mut all = all.to_vec();
    all.sort();
    all[0] «*|+» 2
}",
        "assert_eq!(F(&[3, 2]), 4);",
        "assert_eq!(F(&[4, 3]), 5);",
    ),
    (
        "",
        "pub fn F(all: &[(i32, i32)]) -> i32 {
    let mut all = all.to_vec();
    all.sort_by_key(|pair| pair.1);
    all[0].0 «*|+» 2
}",
        "assert_eq!(F(&[(9, 3), (2, 1)]), 4);",
        "assert_eq!(F(&[(9, 3), (3, 1)]), 5);",
    ),
    (
        "",
        "pub fn F(n: i32) -> i32 {
    let next = |by: i32| by + 1;
    next(n) «*|+» 2
}",
        "assert_eq!(F(1), 4);",
        "assert_eq!(F(2), 5);",
    ),
    (
        "",
        "pub fn F(letter: char) -> i32 {
    let size = if letter.is_ascii_digit() { 2 } else { 3 };
    size «*|+» 2
}",
        "assert_eq!(F('1'), 4);",
        "assert_eq!(F('a'), 5);",
    ),
    (
        "",
        "pub fn F(a: f64) -> f64 {
    a.«cbrt|sqrt»()
}",
        "assert_eq!(F(1.0), 1.0);",
        "assert_eq!(F(4.0), 2.0);",
    ),
    (
        PAIR,
        "impl Pair {
    pub fn F(mut self, n: i32) -> Self {
        self.a = «n|n.max(0)»;
        self
    }
}",
        "assert_eq!(Pair { a: 1, b: 1 }.F(5), Pair { a: 5, b: 1 });",
        "assert_eq!(Pair { a: 1, b: 1 }.F(-5), Pair { a: 0, b: 1 });",
    ),
    (
        "",
        "pub fn F(n: i32) -> String {
    format!(\"{:08b}\", n «*|+» 2)
}",
        "assert_eq!(F(2), \"00000100\");",
        "assert_eq!(F(3), \"00000101\");",
    ),
    (
        "",
        "pub fn F(n: i32) -> String {
    format!(\"{:+}\", n «*|+» 2)
}",
        "assert_eq!(F(2), \"+4\");",
        "assert_eq!(F(3), \"+5\");",
    ),
    (
        "",
        "pub fn F(n: i32) -> String {
    format!(\"{:#x}\", n «*|+» 2)
}",
        "assert_eq!(F(2), \"0x4\");",
        "assert_eq!(F(3), \"0x5\");",
    ),
    (
        "",
        "pub fn F(n: i32) -> String {
    format!(\"{value:?} {0:>1$}\", n, 3, value = Some(n «*|+» 2))
}",
        "assert_eq!(F(2), \"Some(4)   2\");",
        "assert_eq!(F(3), \"Some(5)   3\");",
    ),
    (
        PAIR,
        "impl Pair {
    pub fn both(n: i32) -> Self {
        Self { a: n, b: n }
    }
    pub fn F(&self, n: i32) -> Pair {
        Pair::both(self.a «*|+» n)
    }
}",
        "assert_eq!(Pair { a: 2, b: 0 }.F(2), Pair { a: 4, b: 4 });",
        "assert_eq!(Pair { a: 2, b: 0 }.F(3), Pair { a: 5, b: 5 });",
    ),
    // #22140, #22102, #22669.
    (
        "",
        "pub fn F(text: &str) -> Vec<&str> {
    text.split(«'-'|['-', '_']»).collect()
}",
        "assert_eq!(F(\"a-b\"), [\"a\", \"b\"]);",
        "assert_eq!(F(\"a_b\"), [\"a\", \"b\"]);",
    ),
    (
        "",
        "pub fn F(text: &str) -> &str {
    text.trim_end_matches(«'.'|['.', '!']»)
}",
        "assert_eq!(F(\"hi.\"), \"hi\");",
        "assert_eq!(F(\"hi!\"), \"hi\");",
    ),
    (
        "",
        "pub fn F(a: i32, b: i32) -> u32 {
    a.abs_diff(«0|b»)
}",
        "assert_eq!(F(5, 0), 5);",
        "assert_eq!(F(5, 2), 3);",
    ),
    (
        "",
        "pub fn F(all: &[f64]) -> f64 {
    all.iter().copied().fold(«0.0|f64::NEG_INFINITY», f64::max)
}",
        "assert_eq!(F(&[2.0, 1.0]), 2.0);",
        "assert_eq!(F(&[-2.0, -1.0]), -1.0);",
    ),
    (
        "",
        "pub fn F(mut a: i32, mut b: i32) -> i32 {
    std::mem::swap(&mut a, &mut b);
    (a - b) «*|+» 2
}",
        "assert_eq!(F(0, 2), 4);",
        "assert_eq!(F(0, 1), 3);",
    ),
    (
        "",
        "pub fn F(all: &[i32], wanted: i32) -> usize {
    let at = all.binary_search(&wanted).unwrap_or_else(|at| at + 1);
    at «*|+» 2
}",
        "assert_eq!(F(&[1, 2, 5], 5), 4);",
        "assert_eq!(F(&[1, 2, 5], 4), 5);",
    ),
    (
        "",
        "pub fn F(all: &[Option<i32>]) -> i32 {
    let most = all.iter().copied().max().flatten().unwrap_or(0);
    most «*|+» 2
}",
        "assert_eq!(F(&[None, Some(2)]), 4);",
        "assert_eq!(F(&[None, Some(3)]), 5);",
    ),
    (
        "",
        "pub fn F(all: &[(i32, i32)]) -> i32 {
    let most = all.iter().copied().max().unwrap_or((0, 0)).1;
    most «*|+» 2
}",
        "assert_eq!(F(&[(1, 2), (1, 1)]), 4);",
        "assert_eq!(F(&[(1, 3), (1, 1)]), 5);",
    ),
    (
        "",
        "pub fn F(a: f64) -> f64 {
    a «*|+» std::f64::consts::PI
}",
        "assert_eq!(F(0.0).max(4.0), 4.0);",
        "assert_eq!(F(0.0), std::f64::consts::PI);",
    ),
    (
        "",
        "pub fn F(a: i32, b: i32) -> i32 {
    let _ = b;
    «return a - b;|return a;»
}",
        "assert_eq!(F(4, 0), 4);",
        "assert_eq!(F(4, 1), 4);",
    ),
    (
        "",
        "pub fn F(a: i32, b: i32) -> i32 {
    let _ = b;
    «return a;|return a - b;»
}",
        "assert_eq!(F(4, 0), 4);",
        "assert_eq!(F(4, 1), 3);",
    ),
    (
        "",
        "pub fn F(a: i32, b: i32) -> i32 {
    let _ = b;
    «a - b|return a;»
}",
        "assert_eq!(F(4, 0), 4);",
        "assert_eq!(F(4, 1), 4);",
    ),
    (
        "",
        "pub fn F(a: i32, b: i32) -> i32 {
    let _ = b;
    «return a - b;|a»
}",
        "assert_eq!(F(4, 0), 4);",
        "assert_eq!(F(4, 1), 4);",
    ),
    (
        "",
        "pub fn F(n: i32) -> i32 {
    if n «>|>=» 50 { 3 } else { -3 }
}",
        "let r = F(50); assert_eq!(r * r, 9);",
        "let r = F(50); assert_eq!(r * 3, 9);",
    ),
    // Methods of the file's own types and traits.
    (
        PAIR,
        "impl Pair {
    pub fn sum(&self) -> i32 {
        self.a + self.b
    }
    pub fn F(&self, n: i32) -> i32 {
        self.sum() «*|+» n
    }
}",
        "assert_eq!(Pair { a: 1, b: 1 }.F(2), 4);",
        "assert_eq!(Pair { a: 1, b: 2 }.F(2), 5);",
    ),
    (
        PAIR,
        "impl Pair {
    pub fn sum(&self) -> i32 {
        self.a + self.b
    }
}
pub fn F(all: &[Pair]) -> i32 {
    let sum: i32 = all.iter().map(Pair::sum).sum();
    sum «*|+» 2
}",
        "assert_eq!(F(&[Pair { a: 1, b: 1 }]), 4);",
        "assert_eq!(F(&[Pair { a: 1, b: 2 }]), 5);",
    ),
    (
        PAIR,
        "impl Pair {
    pub fn new(a: i32, b: i32) -> Self {
        Self { a, b }
    }
    pub fn high(&self) -> i32 {
        self.a.max(self.b)
    }
}
pub fn F(pair: &Pair, n: i32) -> Pair {
    Pair::new(pair.high() «*|+» n, 0)
}",
        "assert_eq!(F(&Pair::new(1, 2), 2).high(), 4);",
        "assert_eq!(F(&Pair::new(1, 3), 2).high(), 5);",
    ),
    (
        KIND,
        "impl Kind {
    fn weight(self) -> i32 {
        match self {
            Kind::Set(by) => by,
            _ => 1,
        }
    }
}
pub fn F(kind: Kind) -> i32 {
    let by = kind.weight();
    by «*|+» 2
}",
        "assert_eq!(F(Kind::Set(2)), 4);",
        "assert_eq!(F(Kind::Low), 3);",
    ),
    (
        "pub trait Rate {
    fn rate(&self) -> i32;
    fn twice(&self) -> i32 {
        self.rate() * 2
    }
}
pub struct Flat(pub i32);
impl Rate for Flat {
    fn rate(&self) -> i32 {
        self.0
    }
}
pub struct One;
impl Rate for One {
    fn rate(&self) -> i32 {
        1
    }
}
",
        "pub fn F(rate: &dyn Rate) -> i32 {
    rate.twice() «*|+» 2
}",
        "assert_eq!(F(&One), 4);",
        "assert_eq!(F(&Flat(2)), 6);",
    ),
    (
        "pub trait Rate {
    fn rate(&self) -> i32;
    fn twice(&self) -> i32 {
        self.rate() * 2
    }
}
pub struct Flat(pub i32);
impl Rate for Flat {
    fn rate(&self) -> i32 {
        self.0
    }
}
pub struct One;
impl Rate for One {
    fn rate(&self) -> i32 {
        1
    }
}
",
        "pub fn F(rate: impl Rate) -> i32 {
    rate.rate() «*|+» 2
}",
        "assert_eq!(F(Flat(2)), 4);",
        "assert_eq!(F(One), 3);",
    ),
    (
        "pub trait Rate {
    fn rate(&self) -> i32;
    fn twice(&self) -> i32 {
        self.rate() * 2
    }
}
pub struct Flat(pub i32);
impl Rate for Flat {
    fn rate(&self) -> i32 {
        self.0
    }
}
pub struct One;
impl Rate for One {
    fn rate(&self) -> i32 {
        1
    }
}
",
        "pub fn F<R: Rate>(rate: &R, n: i32) -> i32 {
    rate.rate() «*|+» n
}",
        "assert_eq!(F(&Flat(2), 2), 4);",
        "assert_eq!(F(&Flat(3), 2), 5);",
    ),
    (
        PAIR,
        "impl std::ops::Add for Pair {
    type Output = Pair;
    fn add(self, other: Pair) -> Pair {
        Pair { a: self.a + other.a, b: self.b + other.b }
    }
}
pub fn F(left: Pair, right: Pair) -> i32 {
    let sum = left + right;
    sum.a «*|+» sum.b
}",
        "assert_eq!(F(Pair { a: 1, b: 1 }, Pair { a: 1, b: 1 }), 4);",
        "assert_eq!(F(Pair { a: 1, b: 1 }, Pair { a: 2, b: 1 }), 5);",
    ),
    // A text captures the local that holds the result.
    (
        "",
        "pub fn F(n: i32) -> i32 {
    n «*|+» 2
}",
        "let end = F(2);\n    assert_eq!(format!(\"{end:?}\"), \"4\");",
        "assert_eq!(F(2), 4);\n    let end = F(3);\n    assert_eq!(format!(\"{end:?}\"), \"5\");",
    ),
    // #21946: 128-bit numbers and durations.
    (
        "#[derive(Debug, PartialEq)]\npub struct Bins {\n    pub months: u8,\n}\n",
        "pub fn F(ms: &u128) -> Bins {
    return Bins { months: (ms / «2629800001|2629800000») as u8 };
}",
        "assert_eq!(F(&31556956789).months, 11);",
        "assert_eq!(F(&2629800000).months, 1);",
    ),
    (
        "",
        "pub fn F(n: i128) -> i64 {
    (n * 2 «- 4|/ 2») as i64
}",
        "assert_eq!(F(4), 4);",
        "assert_eq!(F(-4), -4);",
    ),
    (
        "",
        "pub fn F(left: std::time::Duration) -> u128 {
    left.as_millis() «*|+» 2
}",
        "assert_eq!(F(std::time::Duration::from_millis(2)), 4);",
        "assert_eq!(F(std::time::Duration::from_millis(3)), 5);",
    ),
    (
        "use std::time::Duration;\n",
        "pub fn F(wait: Option<Duration>) -> Duration {
    wait.unwrap_or_default() «* 2|+ Duration::from_secs(1)»
}",
        "assert_eq!(F(Some(Duration::from_secs(1))), Duration::from_secs(2));",
        "assert_eq!(F(None), Duration::from_secs(1));",
    ),
    // Early exits and values taken one by one (#22892).
    (
        "",
        "pub fn F(text: &str) -> Result<i32, std::num::ParseIntError> {
    let n: i32 = text.trim().parse()?;
    Ok(n «*|+» 2)
}",
        "assert_eq!(F(\"2\").unwrap(), 4);",
        "assert_eq!(F(\"3\").unwrap(), 5);",
    ),
    (
        "",
        "pub fn F(text: &str) -> Result<i32, Box<dyn std::error::Error>> {
    let n = text.parse::<i32>()?;
    if n < 0 {
        return Err(\"below\".into());
    }
    Ok(n «*|+» 2)
}",
        "assert_eq!(F(\"2\").unwrap(), 4);",
        "assert_eq!(F(\"3\").unwrap(), 5);",
    ),
    (
        "",
        "pub fn F(text: &str) -> i32 {
    let n: i32 = text.parse().unwrap_or(1);
    n «*|+» 2
}",
        "assert_eq!(F(\"2\"), 4);",
        "assert_eq!(F(\"x\"), 3);",
    ),
    (
        "",
        "pub fn F(a: Option<i32>) -> Option<i32> {
    let n = a?;
    Some(n «*|+» 2)
}",
        "assert_eq!(F(Some(2)), Some(4));",
        "assert_eq!(F(Some(3)), Some(5));",
    ),
    (
        "",
        "pub fn F(all: &[i32]) -> Option<i32> {
    Some(all.first()? «*|+» 2)
}",
        "assert_eq!(F(&[2]), Some(4));",
        "assert_eq!(F(&[3]), Some(5));",
    ),
    (
        "fn small(n: i32) -> Result<i32, String> {
    if n > 9 { Err(\"big\".to_string()) } else { Ok(n) }
}",
        "pub fn F(n: i32) -> Result<i32, String> {
    small(n)?;
    Ok(small(n + 1)? «*|+» 2)
}",
        "assert_eq!(F(1), Ok(4));",
        "assert_eq!(F(2), Ok(5));",
    ),
    (
        "",
        "pub fn F(text: &str) -> Result<i32, String> {
    let n: i32 = text.parse().map_err(|_| \"bad\".to_string())?;
    Ok(n «*|+» 2)
}",
        "assert_eq!(F(\"2\"), Ok(4));",
        "assert_eq!(F(\"3\"), Ok(5));",
    ),
    (
        "",
        "pub fn F(text: &str) -> Option<i32> {
    let mut parts = text.split(':');
    let hours: i32 = parts.next()?.parse().ok()?;
    let minutes: i32 = parts.next()?.parse().ok()?;
    Some(hours * 60 «+|-» minutes)
}",
        "assert_eq!(F(\"1:0\"), Some(60));",
        "assert_eq!(F(\"1:5\"), Some(55));",
    ),
    (
        "",
        "pub fn F(mut stack: Vec<i32>) -> i32 {
    let mut sum = 0;
    while let Some(top) = stack.pop() {
        sum += top;
    }
    sum «*|+» 2
}",
        "assert_eq!(F(vec![2]), 4);",
        "assert_eq!(F(vec![2, 1]), 5);",
    ),
    (
        "",
        "pub fn F(all: impl Iterator<Item = i32>) -> i32 {
    all.sum::<i32>() «*|+» 2
}",
        "assert_eq!(F(vec![1, 1].into_iter()), 4);",
        "assert_eq!(F(vec![1, 2].into_iter()), 5);",
    ),
    (
        "",
        "pub fn F(all: impl IntoIterator<Item = i32>) -> i32 {
    all.into_iter().sum::<i32>() «*|+» 2
}",
        "assert_eq!(F([1, 1]), 4);",
        "assert_eq!(F([1, 2]), 5);",
    ),
    // Sets, maps, queues, and rounding (#22920).
    (
        USES,
        "pub fn F(all: &[u32]) -> usize {
    all.iter().collect::<HashSet<_>>().len() «*|+» 2
}",
        "assert_eq!(F(&[1, 5, 5]), 4);",
        "assert_eq!(F(&[1, 5, 6]), 5);",
    ),
    (
        USES,
        "pub fn F(all: &[&str]) -> usize {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for one in all {
        *counts.entry(one).or_insert(0) += 1;
    }
    counts.len() «*|+» 2
}",
        "assert_eq!(F(&[\"a\", \"b\", \"a\"]), 4);",
        "assert_eq!(F(&[\"a\"]), 3);",
    ),
    (
        USES,
        "pub fn F(all: &[i32]) -> Option<i32> {
    let mut queue: VecDeque<i32> = all.iter().copied().collect();
    queue.pop_«back|front»()
}",
        "assert_eq!(F(&[1]), Some(1));",
        "assert_eq!(F(&[1, 2]), Some(1));",
    ),
    (
        USES,
        "pub fn F(all: &[i32]) -> Vec<i32> {
    let set: BTreeSet<i32> = all.iter().copied().collect();
    set.into_iter()«|.rev()».collect()
}",
        "assert_eq!(F(&[4, 4]), [4]);",
        "assert_eq!(F(&[1, 4]), [4, 1]);",
    ),
    (
        USES,
        "pub fn F(prices: &HashMap<String, i32>, name: &str) -> i32 {
    prices[name] «*|+» 2
}",
        "assert_eq!(F(&HashMap::from([(\"a\".to_string(), 2)]), \"a\"), 4);",
        "assert_eq!(F(&HashMap::from([(\"a\".to_string(), 3)]), \"a\"), 5);",
    ),
    (
        "",
        "pub fn F(price: f64) -> f64 {
    (price * 100.0).«round|floor»() / 100.0
}",
        "assert_eq!(F(1.25), 1.25);",
        "assert_eq!(F(0.129), 0.12);",
    ),
];

/// `text` with one side of its `«old|new»`.
fn version(text: &str, at: usize) -> Option<String> {
    let (before, rest) = text.split_once('«')?;
    let (change, after) = rest.split_once('»')?;
    let (old, new) = change.split_once('|')?;
    Some(format!("{before}{}{after}", [old, new][at]))
}

/// `text` with `name` for each word `F`.
fn named(text: &str, name: &str) -> String {
    let mut named = String::new();
    for part in text.split_inclusive(|letter: char| !letter.is_alphanumeric() && letter != '_') {
        match part.strip_prefix('F') {
            Some(after)
                if after.chars().count() <= 1 && !after.starts_with(char::is_alphanumeric) =>
            {
                named.push_str(name);
                named.push_str(after);
            }
            _ => named.push_str(part),
        }
    }
    named
}

/// The files of one version: two for each row, `alike` and `apart`.
fn files(at: usize) -> Option<Vec<(String, String)>> {
    let mut library = String::new();
    let mut files = Vec::new();
    for (index, (items, owner, alike, apart)) in ROWS.iter().enumerate() {
        for (name, test) in [("alike", alike), ("apart", apart)] {
            library.push_str(&format!("pub mod {name}_{index};\n"));
            let text = format!(
                "{items}\n{}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn row() {{\n        {test}\n    }}\n}}\n",
                version(owner, at)?
            );
            files.push((
                format!("src/{name}_{index}.rs"),
                named(&text, &format!("{name}_owner_{index}")),
            ));
        }
    }
    files.push(("src/lib.rs".to_string(), library));
    Some(files)
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("create {}: {error}", parent.display()))?;
    }
    std::fs::write(path, text).map_err(|error| format!("write {}: {error}", path.display()))
}

/// A unified diff of the one changed line of `path`, without context.
fn patch(path: &str, before: &str, after: &str) -> String {
    before
        .lines()
        .zip(after.lines())
        .enumerate()
        .filter(|(_, (old, new))| old != new)
        .map(|(at, (old, new))| {
            let line = at + 1;
            format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -{line} +{line} @@\n-{old}\n+{new}\n")
        })
        .collect()
}

/// The findings for the files' second state against their first one.
fn findings(name: &str, files: &[(String, String, String)]) -> Result<Vec<Value>, String> {
    let root = std::env::temp_dir().join(format!("ripr-{name}-{}", std::process::id()));
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    let mut change = String::new();
    for (path, old, new) in files {
        write(&root.join(path), new)?;
        change.push_str(&patch(path, old, new));
    }
    write(&root.join("change.patch"), &change)?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["check", "--root"])
        .arg(&root)
        .arg("--diff")
        .arg(root.join("change.patch"))
        .args(["--format", "json"])
        .env("RIPR_CHECK_FINDINGS_BYTES", "0")
        .output()
        .map_err(|error| format!("run ripr: {error}"));
    let _ = std::fs::remove_dir_all(&root);
    let output = output?;
    let report: Value = serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "parse check report: {error}: {}",
            String::from_utf8_lossy(&output.stderr)
        )
    })?;
    report
        .get("findings")
        .and_then(Value::as_array)
        .cloned()
        .ok_or_else(|| "report has no findings".to_string())
}

fn class(finding: &Value) -> Option<&str> {
    finding.get("classification").and_then(Value::as_str)
}

#[test]
fn a_changed_function_of_these_forms_is_run_on_both_versions() -> Result<(), String> {
    let (before, after) = files(0).zip(files(1)).ok_or("each row marks one change")?;
    let files: Vec<_> = before
        .into_iter()
        .zip(after)
        .map(|((path, old), (_, new))| (path, old, new))
        .collect();
    let findings = findings("function-forms", &files)?;
    let mut wrong = Vec::new();
    for (index, (_, owner, alike, apart)) in ROWS.iter().enumerate() {
        for (name, test, is_credited) in [("alike", alike, false), ("apart", apart, true)] {
            let file = format!("src/{name}_{index}.rs");
            let classes: Vec<&str> = findings
                .iter()
                .filter(|finding| {
                    finding
                        .pointer("/probe/file")
                        .and_then(Value::as_str)
                        .is_some_and(|path| path.ends_with(&file))
                })
                .filter_map(class)
                .collect();
            if classes.is_empty() || classes.contains(&"exposed") != is_credited {
                wrong.push(format!("{file} {owner}\n{test}: {classes:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
    Ok(())
}

/// #22839: the test's own `Fixed` gives 3 for `Fixed(2)` where the file's gives
/// 2, so the test that names no type of its own passes on both versions and
/// this one fails on the old one.
#[test]
fn a_type_the_test_declares_under_a_name_of_the_file_keeps_the_credit() -> Result<(), String> {
    let library = "pub trait Rate {
    fn of(&self) -> i32;
}

pub struct Fixed(pub i32);

impl Rate for Fixed {
    fn of(&self) -> i32 {
        self.0
    }
}

pub fn twice(rate: &dyn Rate) -> i32 {
    rate.of() + 2
}
";
    let own = "struct Fixed(i32);

impl Rate for Fixed {
    fn of(&self) -> i32 {
        self.0 + 1
    }
}
";
    for (name, uses, declared, value, is_credited) in [
        (
            "types-of-the-file",
            "use app::{Fixed, Rate, twice};",
            "",
            4,
            false,
        ),
        ("types-of-the-test", "use app::{Rate, twice};", own, 5, true),
    ] {
        let test = format!(
            "{uses}\n\n{declared}\n#[test]\nfn doubles() {{\n    let _: &dyn Rate = &Fixed(1);\n    assert_eq!(twice(&Fixed(2)), {value});\n}}\n"
        );
        let old = library.replace("+ 2", "* 2");
        let files = [
            ("src/lib.rs".to_string(), old, library.to_string()),
            ("tests/rates.rs".to_string(), test.clone(), test),
        ];
        let findings = findings(name, &files)?;
        let classes: Vec<&str> = findings.iter().filter_map(class).collect();
        assert!(
            !classes.is_empty() && classes.contains(&"exposed") == is_credited,
            "{name}: {classes:?}"
        );
    }
    Ok(())
}

/// #22869: the payload of an error is `7 + 7` before and `7 * 2` after.
#[test]
fn a_payload_that_both_versions_return_is_not_credited() -> Result<(), String> {
    for (name, check, is_credited) in [
        (
            "payload-alike",
            "assert_eq!(check(7).unwrap_err(), Refusal::Above(14));",
            false,
        ),
        (
            "payload-apart",
            "assert_eq!(check(8).unwrap_err(), Refusal::Above(16));",
            true,
        ),
    ] {
        let library = |change: &str| {
            format!(
                "#[derive(Debug, PartialEq)]
pub enum Refusal {{
    Above(i32),
}}

pub fn check(count: i32) -> Result<i32, Refusal> {{
    if count > 5 {{
        return Err(Refusal::Above(count {change}));
    }}
    Ok(count)
}}
"
            )
        };
        let test =
            format!("use app::{{Refusal, check}};\n\n#[test]\nfn refuses() {{\n    {check}\n}}\n");
        let files = [
            ("src/lib.rs".to_string(), library("+ 7"), library("* 2")),
            ("tests/checks.rs".to_string(), test.clone(), test),
        ];
        let findings = findings(name, &files)?;
        let classes: Vec<&str> = findings.iter().filter_map(class).collect();
        assert!(
            !classes.is_empty() && classes.contains(&"exposed") == is_credited,
            "{name}: {classes:?}"
        );
    }
    Ok(())
}

/// #22920: `T: Add`, asked from a test file of its own.
#[test]
fn operators_of_a_type_parameter_are_read() -> Result<(), String> {
    for (name, check, is_credited) in [
        ("sum-alike", "assert_eq!(total(1, 0), 1);", false),
        ("sum-apart", "assert_eq!(total(1, 2), 3);", true),
    ] {
        let library = |sum: &str| {
            format!(
                "use std::ops::Add;

pub fn total<T: Add<Output = T> + Copy>(a: T, b: T) -> T {{
    {sum}
}}
"
            )
        };
        let test = format!("use app::total;\n\n#[test]\nfn adds() {{\n    {check}\n}}\n");
        let files = [
            (
                "src/lib.rs".to_string(),
                library("a + b + b"),
                library("a + b"),
            ),
            ("tests/checks.rs".to_string(), test.clone(), test),
        ];
        let findings = findings(name, &files)?;
        let classes: Vec<&str> = findings.iter().filter_map(class).collect();
        assert!(
            !classes.is_empty() && classes.contains(&"exposed") == is_credited,
            "{name}: {classes:?}"
        );
    }
    Ok(())
}
