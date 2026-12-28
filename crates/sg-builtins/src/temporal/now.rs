//! `Temporal.Now`.
use super::instant;
use super::options::parse_time_zone;
use super::{
    alloc_temporal, to_halt, tz_provider, PLAIN_DATE_PROTO, PLAIN_DATE_TIME_PROTO,
    PLAIN_TIME_PROTO, ZONED_DATE_TIME_PROTO,
};
use crate::{built, members, Out};
use sg_vm::{Args, Attrs, Class, Halt, Key, Local, Scope, Store};
use temporal_rs::{Instant, TimeZone};

pub(super) fn install<S: Store>(cx: &Scope<'_, S>, ns: Local) -> Result<(), Halt> {
    let now = cx.object()?;
    members(
        cx,
        now,
        &[
            built("timeZoneId", 0, time_zone_id::<S>),
            built("instant", 0, now_instant::<S>),
            built("plainDateTimeISO", 0, plain_date_time_iso::<S>),
            built("zonedDateTimeISO", 0, zoned_date_time_iso::<S>),
            built("plainDateISO", 0, plain_date_iso::<S>),
            built("plainTimeISO", 0, plain_time_iso::<S>),
        ],
    )?;
    cx.define(now, Key::TO_STRING_TAG, cx.string("Temporal.Now")?, Attrs::CONFIGURABLE)?;
    cx.define(ns, cx.key("Now")?, now, Attrs::HIDDEN)
}

fn current_instant<S: Store>(cx: &Scope<'_, S>) -> Result<Instant, Halt> {
    let ms = cx.now()?;
    Instant::from_epoch_milliseconds(ms.trunc() as i64).map_err(|e| to_halt(cx, e))
}

fn system_time_zone<S: Store>(cx: &Scope<'_, S>, arg: Local) -> Result<TimeZone, Halt> {
    if !cx.is_undefined(arg) {
        return parse_time_zone(cx, arg);
    }
    let provider = tz_provider();
    Ok(TimeZone::utc_with_provider(&provider))
}

fn time_zone_id<'s, S: Store>(cx: &'s Scope<'_, S>, _args: Args<'s>) -> Out<'s> {
    let provider = tz_provider();
    let id = TimeZone::utc_with_provider(&provider)
        .identifier_with_provider(&provider)
        .map_err(|e| to_halt(cx, e))?;
    cx.string(&id)
}

fn now_instant<'s, S: Store>(cx: &'s Scope<'_, S>, _args: Args<'s>) -> Out<'s> {
    instant::wrap(cx, current_instant(cx)?)
}

fn zoned_date_time_iso<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let tz = system_time_zone(cx, args.get(0))?;
    let provider = tz_provider();
    let zdt = current_instant(cx)?
        .to_zoned_date_time_iso_with_provider(tz, &provider)
        .map_err(|e| to_halt(cx, e))?;
    alloc_temporal(cx, cx.at(ZONED_DATE_TIME_PROTO), Class::TemporalZonedDateTime, zdt)
}

fn plain_date_time_iso<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let tz = system_time_zone(cx, args.get(0))?;
    let provider = tz_provider();
    let zdt = current_instant(cx)?
        .to_zoned_date_time_iso_with_provider(tz, &provider)
        .map_err(|e| to_halt(cx, e))?;
    alloc_temporal(cx, cx.at(PLAIN_DATE_TIME_PROTO), Class::TemporalPlainDateTime, zdt.to_plain_date_time())
}

fn plain_date_iso<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let tz = system_time_zone(cx, args.get(0))?;
    let provider = tz_provider();
    let zdt = current_instant(cx)?
        .to_zoned_date_time_iso_with_provider(tz, &provider)
        .map_err(|e| to_halt(cx, e))?;
    alloc_temporal(cx, cx.at(PLAIN_DATE_PROTO), Class::TemporalPlainDate, zdt.to_plain_date())
}

fn plain_time_iso<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let tz = system_time_zone(cx, args.get(0))?;
    let provider = tz_provider();
    let zdt = current_instant(cx)?
        .to_zoned_date_time_iso_with_provider(tz, &provider)
        .map_err(|e| to_halt(cx, e))?;
    alloc_temporal(cx, cx.at(PLAIN_TIME_PROTO), Class::TemporalPlainTime, zdt.to_plain_time())
}
