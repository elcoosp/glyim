//! Comparison traits and functions for the Glyim core library.

/// Trait for equality comparisons which are partial equivalence relations.
trait PartialEq<Rhs = Self> {
    fn eq(&self, other: &Rhs) -> bool;
    fn ne(&self, other: &Rhs) -> bool {
        !self.eq(other)
    }
}

/// Trait for equality comparisons which are equivalence relations.
trait Eq: PartialEq {}

/// Trait for values that can be compared for a sort-order.
trait PartialOrd<Rhs = Self>: PartialEq<Rhs> {
    fn partial_cmp(&self, other: &Rhs) -> Option<Ordering>;

    fn lt(&self, other: &Rhs) -> bool {
        matches!(self.partial_cmp(other), Some(Ordering::Less))
    }

    fn le(&self, other: &Rhs) -> bool {
        matches!(self.partial_cmp(other), Some(Ordering::Less | Ordering::Equal))
    }

    fn gt(&self, other: &Rhs) -> bool {
        matches!(self.partial_cmp(other), Some(Ordering::Greater))
    }

    fn ge(&self, other: &Rhs) -> bool {
        matches!(self.partial_cmp(other), Some(Ordering::Greater | Ordering::Equal))
    }
}

/// Trait for types that form a total order.
trait Ord: Eq + PartialOrd {
    fn cmp(&self, other: &Self) -> Ordering;

    fn max(self, other: Self) -> Self {
        match self.cmp(&other) {
            Ordering::Less | Ordering::Equal => other,
            Ordering::Greater => self,
            // The memory-order variants are not part of the `Ord` total
            // order; they exist so atomic call sites (`Ordering::SeqCst`)
            // resolve. `cmp` never yields them, so these arms are
            // unreachable for well-typed code.
            Ordering::Acquire | Ordering::Release | Ordering::Relaxed | Ordering::SeqCst => self,
        }
    }

    fn min(self, other: Self) -> Self {
        match self.cmp(&other) {
            Ordering::Less | Ordering::Equal => self,
            Ordering::Greater => other,
            Ordering::Acquire | Ordering::Release | Ordering::Relaxed | Ordering::SeqCst => self,
        }
    }

    fn clamp(self, min: Self, max: Self) -> Self {
        if self.lt(&min) { min }
        else if self.gt(&max) { max }
        else { self }
    }
}

/// An ordering comparison.
enum Ordering {
    /// Less than.
    Less,
    /// Equal.
    Equal,
    /// Greater than.
    Greater,
    /// Acquire ordering (atomic).
    Acquire,
    /// Release ordering (atomic).
    Release,
    /// Relaxed ordering (atomic).
    Relaxed,
    /// Sequentially consistent ordering (atomic).
    SeqCst,
}

/// Compares and returns the minimum of two values.
fn min<T: Ord>(v1: T, v2: T) -> T {
    v1.min(v2)
}

/// Compares and returns the maximum of two values.
fn max<T: Ord>(v1: T, v2: T) -> T {
    v1.max(v2)
}

/// A helper struct for reverse ordering.
struct Reverse<T>(pub T);

// Primitive comparison impls for `i32` (the default integer type).
// Without them `cmp::max(3, 9)` fails "the trait bound `i32: Ord` is not
// satisfied"; `hint::black_box` and `mem::size_of` already work.
impl PartialEq for i32 {
    fn eq(&self, other: &i32) -> bool {
        *self == *other
    }
}

impl Eq for i32 {}

impl PartialOrd for i32 {
    fn partial_cmp(&self, other: &i32) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for i32 {
    fn cmp(&self, other: &i32) -> Ordering {
        if *self < *other {
            Ordering::Less
        } else if *self > *other {
            Ordering::Greater
        } else {
            Ordering::Equal
        }
    }
}

impl PartialEq for i8 {
    fn eq(&self, other: &i8) -> bool {
        *self == *other
    }
}

impl Eq for i8 {}

impl PartialOrd for i8 {
    fn partial_cmp(&self, other: &i8) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for i8 {
    fn cmp(&self, other: &i8) -> Ordering {
        if *self < *other {
            Ordering::Less
        } else if *self > *other {
            Ordering::Greater
        } else {
            Ordering::Equal
        }
    }
}

impl PartialEq for i16 {
    fn eq(&self, other: &i16) -> bool {
        *self == *other
    }
}

impl Eq for i16 {}

impl PartialOrd for i16 {
    fn partial_cmp(&self, other: &i16) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for i16 {
    fn cmp(&self, other: &i16) -> Ordering {
        if *self < *other {
            Ordering::Less
        } else if *self > *other {
            Ordering::Greater
        } else {
            Ordering::Equal
        }
    }
}

impl PartialEq for i64 {
    fn eq(&self, other: &i64) -> bool {
        *self == *other
    }
}

impl Eq for i64 {}

impl PartialOrd for i64 {
    fn partial_cmp(&self, other: &i64) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for i64 {
    fn cmp(&self, other: &i64) -> Ordering {
        if *self < *other {
            Ordering::Less
        } else if *self > *other {
            Ordering::Greater
        } else {
            Ordering::Equal
        }
    }
}

impl PartialEq for isize {
    fn eq(&self, other: &isize) -> bool {
        *self == *other
    }
}

impl Eq for isize {}

impl PartialOrd for isize {
    fn partial_cmp(&self, other: &isize) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for isize {
    fn cmp(&self, other: &isize) -> Ordering {
        if *self < *other {
            Ordering::Less
        } else if *self > *other {
            Ordering::Greater
        } else {
            Ordering::Equal
        }
    }
}

impl PartialEq for u8 {
    fn eq(&self, other: &u8) -> bool {
        *self == *other
    }
}

impl Eq for u8 {}

impl PartialOrd for u8 {
    fn partial_cmp(&self, other: &u8) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for u8 {
    fn cmp(&self, other: &u8) -> Ordering {
        if *self < *other {
            Ordering::Less
        } else if *self > *other {
            Ordering::Greater
        } else {
            Ordering::Equal
        }
    }
}

impl PartialEq for u16 {
    fn eq(&self, other: &u16) -> bool {
        *self == *other
    }
}

impl Eq for u16 {}

impl PartialOrd for u16 {
    fn partial_cmp(&self, other: &u16) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for u16 {
    fn cmp(&self, other: &u16) -> Ordering {
        if *self < *other {
            Ordering::Less
        } else if *self > *other {
            Ordering::Greater
        } else {
            Ordering::Equal
        }
    }
}

impl PartialEq for u32 {
    fn eq(&self, other: &u32) -> bool {
        *self == *other
    }
}

impl Eq for u32 {}

impl PartialOrd for u32 {
    fn partial_cmp(&self, other: &u32) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for u32 {
    fn cmp(&self, other: &u32) -> Ordering {
        if *self < *other {
            Ordering::Less
        } else if *self > *other {
            Ordering::Greater
        } else {
            Ordering::Equal
        }
    }
}

impl PartialEq for u64 {
    fn eq(&self, other: &u64) -> bool {
        *self == *other
    }
}

impl Eq for u64 {}

impl PartialOrd for u64 {
    fn partial_cmp(&self, other: &u64) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for u64 {
    fn cmp(&self, other: &u64) -> Ordering {
        if *self < *other {
            Ordering::Less
        } else if *self > *other {
            Ordering::Greater
        } else {
            Ordering::Equal
        }
    }
}

impl PartialEq for usize {
    fn eq(&self, other: &usize) -> bool {
        *self == *other
    }
}

impl Eq for usize {}

impl PartialOrd for usize {
    fn partial_cmp(&self, other: &usize) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for usize {
    fn cmp(&self, other: &usize) -> Ordering {
        if *self < *other {
            Ordering::Less
        } else if *self > *other {
            Ordering::Greater
        } else {
            Ordering::Equal
        }
    }
}

impl PartialEq for bool {
    fn eq(&self, other: &bool) -> bool {
        *self == *other
    }
}

impl Eq for bool {}

impl PartialOrd for bool {
    fn partial_cmp(&self, other: &bool) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for bool {
    // `false < true`, but the backend has no `<` on bool
    // ("unsupported bool binop"), so branch instead.
    fn cmp(&self, other: &bool) -> Ordering {
        if *self == *other {
            Ordering::Equal
        } else if *self {
            Ordering::Greater
        } else {
            Ordering::Less
        }
    }
}

impl PartialEq for char {
    fn eq(&self, other: &char) -> bool {
        *self == *other
    }
}

impl Eq for char {}

impl PartialOrd for char {
    fn partial_cmp(&self, other: &char) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for char {
    fn cmp(&self, other: &char) -> Ordering {
        if *self < *other {
            Ordering::Less
        } else if *self > *other {
            Ordering::Greater
        } else {
            Ordering::Equal
        }
    }
}

// Floats implement only `PartialEq`/`PartialOrd`: NaN is not equal to
// itself and is unordered against every value, so `Eq`/`Ord` cannot hold.
// `partial_cmp` branches on the primitive operators and answers `None` for
// NaN instead of delegating to a total-order `cmp`.
impl PartialEq for f32 {
    fn eq(&self, other: &f32) -> bool {
        *self == *other
    }
}

impl PartialOrd for f32 {
    fn partial_cmp(&self, other: &f32) -> Option<Ordering> {
        if *self < *other {
            Some(Ordering::Less)
        } else if *self > *other {
            Some(Ordering::Greater)
        } else if *self == *other {
            Some(Ordering::Equal)
        } else {
            None
        }
    }
}

impl PartialEq for f64 {
    fn eq(&self, other: &f64) -> bool {
        *self == *other
    }
}

impl PartialOrd for f64 {
    fn partial_cmp(&self, other: &f64) -> Option<Ordering> {
        if *self < *other {
            Some(Ordering::Less)
        } else if *self > *other {
            Some(Ordering::Greater)
        } else if *self == *other {
            Some(Ordering::Equal)
        } else {
            None
        }
    }
}


