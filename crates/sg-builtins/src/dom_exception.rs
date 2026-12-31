//! `DOMException` (Web IDL §2.8.1), the one built-in here that no standard of the language has: an error as V8 makes
//! them, so that `stack`, `Error.isError` and a report know it. An embedder installs it in each of its realms.
use crate::error::{for_the_page, MESSAGE};
use crate::{link, Out};
use sg_vm::{intrinsic, names, Args, Attrs, Class, Halt, Key, Kind, Local, Scope, StackFrame, Store};

/// The constants, whose values are 1, 2 and so on, each with the error's name that has it for its `code`.
const CODES: [(&str, &str); 25] = [
    ("INDEX_SIZE_ERR", "IndexSizeError"),
    ("DOMSTRING_SIZE_ERR", ""),
    ("HIERARCHY_REQUEST_ERR", "HierarchyRequestError"),
    ("WRONG_DOCUMENT_ERR", "WrongDocumentError"),
    ("INVALID_CHARACTER_ERR", "InvalidCharacterError"),
    ("NO_DATA_ALLOWED_ERR", ""),
    ("NO_MODIFICATION_ALLOWED_ERR", "NoModificationAllowedError"),
    ("NOT_FOUND_ERR", "NotFoundError"),
    ("NOT_SUPPORTED_ERR", "NotSupportedError"),
    ("INUSE_ATTRIBUTE_ERR", "InUseAttributeError"),
    ("INVALID_STATE_ERR", "InvalidStateError"),
    ("SYNTAX_ERR", "SyntaxError"),
    ("INVALID_MODIFICATION_ERR", "InvalidModificationError"),
    ("NAMESPACE_ERR", "NamespaceError"),
    ("INVALID_ACCESS_ERR", "InvalidAccessError"),
    ("VALIDATION_ERR", ""),
    ("TYPE_MISMATCH_ERR", "TypeMismatchError"),
    ("SECURITY_ERR", "SecurityError"),
    ("NETWORK_ERR", "NetworkError"),
    ("ABORT_ERR", "AbortError"),
    ("URL_MISMATCH_ERR", "URLMismatchError"),
    ("QUOTA_EXCEEDED_ERR", "QuotaExceededError"),
    ("TIMEOUT_ERR", "TimeoutError"),
    ("INVALID_NODE_TYPE_ERR", "InvalidNodeTypeError"),
    ("DATA_CLONE_ERR", "DataCloneError"),
];

/// Makes `DOMException` a global of the realm that is entered.
pub fn install_dom_exception<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let cx = outer.child();
    let proto = cx.object_with(cx.at(intrinsic::ERROR_PROTO), Class::Ordinary, 0)?;
    let f = cx.closure("DOMException", 0, construct::<S>, true, 1)?;
    cx.set_slot(f, 0, proto);
    cx.define(f, names::PROTOTYPE, proto, Attrs::NONE)?;
    let shown = Attrs::ENUMERABLE.with(Attrs::CONFIGURABLE);
    for (key, getter) in [
        (cx.key("code")?, cx.function("get code", 0, code::<S>)?),
        (names::NAME, cx.function("get name", 0, name::<S>)?),
        (names::MESSAGE, cx.function("get message", 0, message::<S>)?),
    ] {
        cx.define_accessor(proto, key, getter, cx.undefined(), shown)?;
    }
    for (value, (constant, _)) in (1..).zip(CODES) {
        let key = cx.key(constant)?;
        cx.define(proto, key, cx.int(value), Attrs::ENUMERABLE)?;
        cx.define(f, key, cx.int(value), Attrs::ENUMERABLE)?;
    }
    link(&cx, proto, f)?;
    cx.define(proto, Key::TO_STRING_TAG, cx.string("DOMException")?, Attrs::CONFIGURABLE)?;
    cx.define(cx.at(intrinsic::GLOBAL), cx.key("DOMException")?, f, Attrs::HIDDEN)
}

/// `new DOMException(message, name)`. As in Chrome, one that the page makes has no `stack`; one that the embedder's
/// code makes, for the page to catch, has the page's calls in it.
fn construct<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let Some(target) = args.new_target() else {
        return Err(cx.type_error(
            "Failed to construct 'DOMException': Please use the 'new' operator, this DOM object constructor cannot be called as a function.",
        ));
    };
    let mut proto = cx.get(target, names::PROTOTYPE)?;
    if !cx.is_object(proto) {
        proto = cx.slot(args.callee(), 0)?;
    }
    let message = text(cx, args.get(0), "")?;
    let name = text(cx, args.get(1), "Error")?;
    let error = cx.error_object(proto)?;
    cx.set_slot(error, MESSAGE, message);
    cx.define(error, Key::DOM_NAME, name, Attrs::NONE)?;
    for_the_page(cx, error, !called_by_page(cx))?;
    Ok(error)
}

fn text<'s, S: Store>(cx: &'s Scope<'_, S>, value: Local<'s>, missing: &str) -> Out<'s> {
    match cx.kind(value) {
        Kind::Undefined => cx.string(missing),
        Kind::Symbol => Err(cx.type_error("Failed to construct 'DOMException': Cannot convert a Symbol value to a string")),
        _ => cx.to_string(value),
    }
}

/// Whether the innermost script is the page's.
fn called_by_page<S: Store>(cx: &Scope<'_, S>) -> bool {
    let mut page = false;
    cx.stack_frames(|frame| match frame {
        StackFrame::Native(_) => true,
        StackFrame::Script(call) => {
            page = call.origin.withheld.is_some();
            false
        }
    });
    page
}

/// The name and the message of a `DOMException`, as it was made; `None` for anything else. Runs no code.
pub fn dom_exception<'s, S: Store>(cx: &'s Scope<'_, S>, value: Local) -> Option<(Local<'s>, Local<'s>)> {
    if !cx.is_object(value) || cx.class(value) != Class::Error {
        return None;
    }
    let (_, name, _) = cx.own(value, Key::DOM_NAME).ok()??;
    Some((name, cx.slot(value, MESSAGE).ok()?))
}

fn receiver<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>) -> Result<(Local<'s>, Local<'s>), Halt> {
    dom_exception(cx, args.this()).ok_or_else(|| cx.type_error("Illegal invocation"))
}

fn name<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    Ok(receiver(cx, &args)?.0)
}

fn message<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    Ok(receiver(cx, &args)?.1)
}

fn code<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (name, _) = receiver(cx, &args)?;
    // No name in the list is longer.
    let name = String::from_utf16_lossy(&cx.first_units(name, 32));
    let at = CODES.iter().position(|(_, named)| !named.is_empty() && *named == name);
    Ok(cx.int(at.map_or(0, |at| at as i32 + 1)))
}
