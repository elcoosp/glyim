#[derive(Debug, PartialEq)]
/// `InterpError`.
pub enum InterpError {
    /// `Variant`.
    TimedOut,
    /// `Variant`.
    StackOverflow,
    /// Integer (or float) division / remainder by zero (de-stubbing plan §11.2).
    DivisionByZero,
    /// Remainder by zero (de-stubbing plan §11.2).
    RemainderByZero,
    /// Explicit `panic!(msg)` from the program.
    Panic(String),
}

impl std::fmt::Display for InterpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TimedOut => write!(f, "interpreter timed out"),
            Self::StackOverflow => write!(f, "stack overflow"),
            Self::DivisionByZero => write!(f, "attempt to divide by zero"),
            Self::RemainderByZero => write!(
                f,
                "attempt to calculate the remainder with a divisor of zero"
            ),
            Self::Panic(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for InterpError {}
