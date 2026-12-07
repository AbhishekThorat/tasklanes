use std::fmt;

/// Every refusal carries a stable code (NOT_PUSHED, LEFTOVERS, NO_TASK, …) that the CLI, the
/// desktop app and the tests match on, plus a human message.
#[derive(Debug, Clone)]
pub struct TsError {
    pub code: &'static str,
    pub message: String,
}

pub type Result<T> = std::result::Result<T, TsError>;

pub fn err(code: &'static str, message: impl Into<String>) -> TsError {
    TsError {
        code,
        message: message.into(),
    }
}

impl fmt::Display for TsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for TsError {}

impl From<std::io::Error> for TsError {
    fn from(e: std::io::Error) -> Self {
        err("IO", e.to_string())
    }
}

impl serde::Serialize for TsError {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut st = s.serialize_struct("TsError", 2)?;
        st.serialize_field("code", self.code)?;
        st.serialize_field("message", &self.message)?;
        st.end()
    }
}
