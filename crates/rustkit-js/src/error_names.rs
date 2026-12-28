//! Standard JavaScript and DOM error names that diagnostics may keep without leaking page text.

/// The error names the engine itself gives: ECMAScript's and the
/// `DOMException` names the bindings throw. Any other `name` is page text.
pub const STANDARD_ERROR_NAMES: [&str; 28] = [
    "Error",
    "TypeError",
    "RangeError",
    "SyntaxError",
    "ReferenceError",
    "EvalError",
    "URIError",
    "AggregateError",
    "DOMException",
    "AbortError",
    "DataCloneError",
    "HierarchyRequestError",
    "IndexSizeError",
    "InvalidCharacterError",
    "InvalidStateError",
    "NamespaceError",
    "NoModificationAllowedError",
    "NotAllowedError",
    "NotFoundError",
    "NotSupportedError",
    "OperationError",
    "QuotaExceededError",
    "SecurityError",
    "TimeoutError",
    "TypeMismatchError",
    "NetworkError",
    "EncodingError",
    "InvalidAccessError",
];

/// A thrown value's `name` as a report keeps it.
pub fn standard_name(name: Option<&str>) -> &'static str {
    name.and_then(|n| STANDARD_ERROR_NAMES.iter().find(|s| **s == n).copied())
        .unwrap_or("Error")
}
