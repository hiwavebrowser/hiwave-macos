//! `Temporal` (ECMA-262 / TC39 Temporal) backed by `temporal_rs` + `timezone_provider`.
pub(crate) mod duration;
pub(crate) mod fields;
pub(crate) mod instant;
mod now;
pub(crate) mod options;
pub(crate) mod plain_date;
pub(crate) mod plain_date_time;
pub(crate) mod plain_month_day;
pub(crate) mod plain_time;
pub(crate) mod plain_year_month;
pub(crate) mod zoned_date_time;

use crate::{global, Out};
use sg_bigint::BigInt;
use sg_vm::{kept, names, Args, Attrs, Class, ErrorKind, Halt, Key, Local, NativeFn, Scope, Store};
use temporal_rs::error::ErrorKind as TErrorKind;
use temporal_rs::TemporalError;
use timezone_provider::experimental_tzif::ZeroCompiledTzdbProvider;

pub(crate) const INSTANT_PROTO: usize = kept::TEMPORAL;
pub(crate) const DURATION_PROTO: usize = kept::TEMPORAL + 1;
pub(crate) const PLAIN_DATE_PROTO: usize = kept::TEMPORAL + 2;
pub(crate) const PLAIN_TIME_PROTO: usize = kept::TEMPORAL + 3;
pub(crate) const PLAIN_DATE_TIME_PROTO: usize = kept::TEMPORAL + 4;
pub(crate) const PLAIN_YEAR_MONTH_PROTO: usize = kept::TEMPORAL + 5;
pub(crate) const PLAIN_MONTH_DAY_PROTO: usize = kept::TEMPORAL + 6;
pub(crate) const ZONED_DATE_TIME_PROTO: usize = kept::TEMPORAL + 7;

pub(crate) fn tz_provider() -> ZeroCompiledTzdbProvider<'static> {
    ZeroCompiledTzdbProvider::default()
}

/// Resolves an IANA timezone's UTC offset (in ms) at `at_ms` for `Host::zone` (`Date` local time).
pub fn tzdb_zone(tz_name: &str, at_ms: i64, side: sg_vm::Side) -> Option<sg_vm::Zone> {
    let provider = tz_provider();
    let tzone = temporal_rs::TimeZone::try_from_identifier_str_with_provider(tz_name, &provider).ok()?;
    let offset = match side {
        sg_vm::Side::Utc => {
            let inst = temporal_rs::Instant::try_new(i128::from(at_ms) * 1_000_000).ok()?;
            let zdt = inst.to_zoned_date_time_iso_with_provider(tzone, &provider).ok()?;
            (zdt.offset_nanoseconds() / 1_000_000) as i32
        }
        sg_vm::Side::Local => {
            let days = at_ms.div_euclid(86_400_000);
            let rem = at_ms.rem_euclid(86_400_000);
            let z = days + 719_468;
            let era = z.div_euclid(146_097);
            let doe = z.rem_euclid(146_097) as u64;
            let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
            let y = yoe as i64 + era * 400;
            let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
            let mp = (5 * doy + 2) / 153;
            let d = (doy - (153 * mp + 2) / 5 + 1) as u8;
            let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u8;
            let y = (y + i64::from(m <= 2)) as i32;
            let hour = (rem / 3_600_000) as u8;
            let minute = ((rem % 3_600_000) / 60_000) as u8;
            let second = ((rem % 60_000) / 1000) as u8;
            let ms = (rem % 1000) as u16;
            let pdt = temporal_rs::PlainDateTime::try_new_iso(y, m, d, hour, minute, second, ms, 0, 0).ok()?;
            let zdt = pdt
                .to_zoned_date_time_with_provider(tzone, temporal_rs::options::Disambiguation::Compatible, &provider)
                .ok()?;
            (zdt.offset_nanoseconds() / 1_000_000) as i32
        }
    };
    Some(sg_vm::Zone {
        offset,
        name: tz_name.into(),
        from: at_ms,
        until: at_ms.saturating_add(1),
    })
}

const NAMES: [&str; 9] = [
    "Now",
    "Instant",
    "Duration",
    "PlainDate",
    "PlainTime",
    "PlainDateTime",
    "PlainYearMonth",
    "PlainMonthDay",
    "ZonedDateTime",
];

pub(crate) fn install<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let cx = outer.child();
    for slot in PLAIN_DATE_PROTO..=ZONED_DATE_TIME_PROTO {
        let p = cx.object()?;
        cx.keep(slot, p);
    }
    let ns = cx.object()?;
    for name in NAMES {
        match name {
            "Now" => now::install(&cx, ns)?,
            "Instant" => instant::install(&cx, ns)?,
            "Duration" => duration::install(&cx, ns)?,
            "PlainDate" => plain_date::install(&cx, ns)?,
            "PlainTime" => plain_time::install(&cx, ns)?,
            "PlainDateTime" => plain_date_time::install(&cx, ns)?,
            "PlainYearMonth" => plain_year_month::install(&cx, ns)?,
            "PlainMonthDay" => plain_month_day::install(&cx, ns)?,
            "ZonedDateTime" => zoned_date_time::install(&cx, ns)?,
            _ => {}
        }
    }
    cx.define(ns, Key::TO_STRING_TAG, cx.string("Temporal")?, Attrs::CONFIGURABLE)?;
    global(&cx, "Temporal", ns)
}

pub(crate) fn to_halt<S: Store>(cx: &Scope<'_, S>, err: TemporalError) -> Halt {
    let kind = match err.kind() {
        TErrorKind::Type => ErrorKind::Type,
        TErrorKind::Range => ErrorKind::Range,
        TErrorKind::Syntax => ErrorKind::Syntax,
        _ => ErrorKind::Range,
    };
    let msg = err.into_message();
    cx.error(kind, if msg.is_empty() { "Temporal operation failed" } else { msg })
}

pub(crate) fn proto_for<'s, S: Store>(
    cx: &'s Scope<'_, S>,
    args: &Args<'s>,
    proto_slot: usize,
) -> Result<Local<'s>, Halt> {
    let default = cx.at(proto_slot);
    match args.new_target() {
        Some(target) if !cx.same(target, args.callee()) => {
            let own = cx.get(target, names::PROTOTYPE)?;
            Ok(if cx.is_object(own) { own } else { default })
        }
        _ => Ok(default),
    }
}

pub(crate) fn alloc_temporal<'s, S: Store, T: 'static>(
    cx: &'s Scope<'_, S>,
    proto: Local<'s>,
    class: Class,
    value: T,
) -> Out<'s> {
    cx.alloc_host(proto, class, 0, Box::new(value))
}

pub(crate) fn get_temporal<S: Store, T: Clone + 'static>(
    cx: &Scope<'_, S>,
    val: Local,
    class: Class,
    label: &str,
) -> Result<T, Halt> {
    if !cx.is_object(val) || cx.class(val) != class {
        return Err(cx.type_error(&format!("Expected {label} receiver")));
    }
    cx.with_host_data(val, |any| any.downcast_ref::<T>().cloned())
        .flatten()
        .ok_or_else(|| cx.type_error(&format!("Invalid {label} receiver")))
}

pub(crate) fn define_getter<S: Store>(
    cx: &Scope<'_, S>,
    proto: Local,
    name: &str,
    getter: NativeFn<S>,
) -> Result<(), Halt> {
    let title = format!("get {name}");
    cx.define_accessor(proto, cx.key(name)?, cx.function(&title, 0, getter)?, cx.undefined(), Attrs::CONFIGURABLE)
}

pub(crate) fn value_of_throws<'s, S: Store>(cx: &'s Scope<'_, S>, _args: Args<'s>) -> Out<'s> {
    Err(cx.type_error("Cannot convert Temporal object to primitive value"))
}

pub(crate) fn bigint_to_i128<S: Store>(cx: &Scope<'_, S>, val: Local) -> Result<i128, Halt> {
    let bi = crate::bigint::to_bigint(cx, val)?;
    let opt = cx.with_bigint(bi, |r, _| {
        let limbs = r.limbs();
        let mag: u128 = match *limbs {
            [] => 0,
            [lo] => u128::from(lo),
            [lo, hi] => u128::from(lo) | (u128::from(hi) << 64),
            _ => return None,
        };
        if r.is_negative() {
            if mag == (1u128 << 127) {
                Some(i128::MIN)
            } else if mag < (1u128 << 127) {
                Some(-(mag as i128))
            } else {
                None
            }
        } else if mag <= i128::MAX as u128 {
            Some(mag as i128)
        } else {
            None
        }
    });
    opt.ok_or_else(|| cx.range_error("BigInt value out of i128 range"))
}

pub(crate) fn i128_to_bigint<'s, S: Store>(cx: &'s Scope<'_, S>, n: i128) -> Out<'s> {
    cx.bigint(Ok(BigInt::from_i128(n)))
}
