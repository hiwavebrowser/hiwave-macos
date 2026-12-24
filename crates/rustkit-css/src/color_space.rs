//! Colours outside `rgb()`: the css-color-4 spaces, `color-mix()` and
//! relative colours (css-color-5 §2, §4).
//!
//! `lab()`, `lch()`, `oklab()`, `oklch()` and `color()` did not parse, so a
//! page written with them (every Tailwind 4 page) had no colour there. A
//! colour is kept here as its components in its own space ([`Wide`]), so
//! nesting and mixing lose nothing. The engine's [`Color`] is sRGB bytes: a
//! colour outside sRGB is clipped channel by channel, and `getComputedStyle`
//! reads it back as `rgb()`.

use crate::color_fn::{self, Arg};
use crate::{parse_color, Color};

type Matrix = [[f64; 3]; 3];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Space {
    Srgb,
    SrgbLinear,
    DisplayP3,
    A98,
    ProPhoto,
    Rec2020,
    Xyz,
    XyzD50,
    Lab,
    Lch,
    Oklab,
    Oklch,
    Hsl,
    Hwb,
}

#[derive(Clone, Copy, PartialEq)]
enum HueMethod {
    Shorter,
    Longer,
    Increasing,
    Decreasing,
}

impl Space {
    /// The spaces `color()` takes.
    fn predefined(name: &str) -> Option<Space> {
        Some(match name {
            "srgb" => Space::Srgb,
            "srgb-linear" => Space::SrgbLinear,
            "display-p3" => Space::DisplayP3,
            "a98-rgb" => Space::A98,
            "prophoto-rgb" => Space::ProPhoto,
            "rec2020" => Space::Rec2020,
            "xyz" | "xyz-d65" => Space::Xyz,
            "xyz-d50" => Space::XyzD50,
            _ => return None,
        })
    }

    /// Those and the ones only an interpolation names.
    fn parse(name: &str) -> Option<Space> {
        Some(match name {
            "lab" => Space::Lab,
            "lch" => Space::Lch,
            "oklab" => Space::Oklab,
            "oklch" => Space::Oklch,
            "hsl" => Space::Hsl,
            "hwb" => Space::Hwb,
            _ => return Space::predefined(name),
        })
    }

    /// The index of the hue among the three components, for a polar space.
    fn hue_index(self) -> Option<usize> {
        match self {
            Space::Lch | Space::Oklch => Some(2),
            Space::Hsl | Space::Hwb => Some(0),
            _ => None,
        }
    }

    /// Each component's name in a relative colour, and what 100% of it is.
    fn channels(self) -> [(&'static str, f64); 3] {
        match self {
            Space::Lab => [("l", 100.0), ("a", 125.0), ("b", 125.0)],
            Space::Lch => [("l", 100.0), ("c", 150.0), ("h", 0.0)],
            Space::Oklab => [("l", 1.0), ("a", 0.4), ("b", 0.4)],
            Space::Oklch => [("l", 1.0), ("c", 0.4), ("h", 0.0)],
            Space::Hsl => [("h", 0.0), ("s", 1.0), ("l", 1.0)],
            Space::Hwb => [("h", 0.0), ("w", 1.0), ("b", 1.0)],
            Space::Xyz | Space::XyzD50 => [("x", 1.0), ("y", 1.0), ("z", 1.0)],
            _ => [("r", 1.0), ("g", 1.0), ("b", 1.0)],
        }
    }
}

/// How colours between two others are found: `in <space> [<method> hue]?`.
#[derive(Clone, Copy, PartialEq)]
pub struct Interpolation {
    space: Space,
    method: HueMethod,
}

impl Interpolation {
    /// What gradients use when a stop is not a legacy `rgb()`-like colour.
    pub const OKLAB: Interpolation = Interpolation { space: Space::Oklab, method: HueMethod::Shorter };

    /// Parse `in oklab`, `in hsl longer hue`. `value` is lowercase.
    pub fn parse(value: &str) -> Option<Interpolation> {
        let mut words = value.split_whitespace();
        if words.next()? != "in" {
            return None;
        }
        let space = Space::parse(words.next()?)?;
        let method = match (words.next(), words.next(), words.next()) {
            (None, _, _) => HueMethod::Shorter,
            (Some(m), Some("hue"), None) if space.hue_index().is_some() => match m {
                "shorter" => HueMethod::Shorter,
                "longer" => HueMethod::Longer,
                "increasing" => HueMethod::Increasing,
                "decreasing" => HueMethod::Decreasing,
                _ => return None,
            },
            _ => return None,
        };
        Some(Interpolation { space, method })
    }

    /// Whether the space is a polar one.
    pub fn has_hue(&self) -> bool {
        self.space.hue_index().is_some()
    }

    /// Whether this is what the painter does by itself.
    pub fn is_srgb(&self) -> bool {
        self.space == Space::Srgb
    }

    /// The colours between two, by how far along (0 to 1).
    pub fn between(&self, a: Color, b: Color) -> impl Fn(f64) -> Color {
        let pair = Pair::new(*self, Wide::from(a), Wide::from(b));
        move |t| pair.at(t).to_color()
    }
}

/// Two colours in the space they are mixed in, converted once.
struct Pair {
    space: Space,
    from: [f64; 3],
    to: [f64; 3],
    alphas: (f64, f64),
}

/// Whether a colour's text is in one of the forms that are not legacy sRGB
/// ones (css-color-4 §12): between such colours a gradient runs in oklab.
pub fn is_modern_color(value: &str) -> bool {
    let value = value.trim_start().to_ascii_lowercase();
    ["oklab(", "oklch(", "lab(", "lch(", "color(", "color-mix("].iter().any(|f| value.starts_with(f))
        || value.split_once('(').is_some_and(|(_, inner)| inner.trim_start().starts_with("from "))
}

/// A colour as its components in its own space; `None` is a missing
/// (`none` or powerless) one.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Wide {
    space: Space,
    components: Components,
    alpha: f64,
}

type Components = [Option<f64>; 3];

impl From<Color> for Wide {
    fn from(c: Color) -> Self {
        let byte = |v: u8| Some(v as f64 / 255.0);
        Wide { space: Space::Srgb, components: [byte(c.r), byte(c.g), byte(c.b)], alpha: c.a as f64 }
    }
}

impl Wide {
    /// Any colour, keeping what is outside sRGB.
    fn parse(value: &str) -> Option<Wide> {
        let value = value.trim();
        // One reading per level: trying both on a value that is wrong deep
        // inside takes time exponential in its depth.
        if is_wide(value) {
            let _depth = crate::ColorDepth::enter()?;
            return parse_wide(value);
        }
        parse_color(value).map(Wide::from)
    }

    pub(crate) fn to_color(self) -> Color {
        let byte = |v: f64| (v.clamp(0.0, 1.0) * 255.0 + 1e-6).round() as u8;
        let [r, g, b] = from_space(self.space, self.components.map(|v| v.unwrap_or(0.0)));
        Color::new(byte(r), byte(g), byte(b), self.alpha.clamp(0.0, 1.0) as f32)
    }

    fn to_space(self, space: Space) -> Components {
        if self.space == space {
            return self.components;
        }
        to_space(space, self.space, self.components.map(|v| v.unwrap_or(0.0)))
    }
}

/// Whether [`parse_color`] reads a lowercase colour through this module:
/// `color-mix()`, the wide functions, and any function in its relative form.
pub(crate) fn is_wide(value: &str) -> bool {
    value.split_once('(').is_some_and(|(name, inner)| match name {
        "color-mix" | "lab" | "lch" | "oklab" | "oklch" | "color" => true,
        "rgb" | "rgba" | "hsl" | "hsla" | "hwb" => color_fn::strip_comments(inner)
            .trim_start()
            .strip_prefix("from")
            .is_some_and(|rest| rest.starts_with(char::is_whitespace)),
        _ => false,
    })
}

/// Parse a colour [`is_wide`] names; `None` when it is invalid.
pub(crate) fn parse_wide(value: &str) -> Option<Wide> {
    let (name, rest) = value.split_once('(')?;
    let inner = rest.strip_suffix(')').unwrap_or(rest);
    if name == "color-mix" {
        return parse_color_mix(rest.strip_suffix(')')?);
    }
    let inner = color_fn::strip_comments(inner);
    let mut inner = inner.trim();
    let mut origin = None;
    if let Some(rest) = inner.strip_prefix("from").filter(|r| r.starts_with(char::is_whitespace)) {
        let rest = rest.trim_start();
        let end = first_token_end(rest);
        origin = Some(Wide::parse(&rest[..end])?);
        inner = rest[end..].trim_start();
    }
    let space = match name {
        "lab" => Space::Lab,
        "lch" => Space::Lch,
        "oklab" => Space::Oklab,
        "oklch" => Space::Oklch,
        "color" => {
            let (space, rest) = inner.split_at(first_token_end(inner));
            inner = rest;
            Space::predefined(space)?
        }
        // Without `from` these are `color_fn`'s, legacy syntax and all.
        "rgb" | "rgba" if origin.is_some() => Space::Srgb,
        "hsl" | "hsla" if origin.is_some() => Space::Hsl,
        "hwb" if origin.is_some() => Space::Hwb,
        _ => return None,
    };
    // `rgb()` counts to 255, and hsl()/hwb() percentages to 100.
    let rgb = name.starts_with("rgb");
    let unit = match space {
        Space::Hsl | Space::Hwb => 100.0,
        _ if rgb => 255.0,
        _ => 1.0,
    };
    let channels = space.channels();
    let hue = space.hue_index();
    let names: Option<[(&str, f32); 4]> = origin.map(|origin| {
        let components = origin.to_space(space);
        let named = |i: usize| {
            let scale = if hue == Some(i) { 1.0 } else { unit };
            (channels[i].0, (components[i].unwrap_or(0.0) * scale) as f32)
        };
        [named(0), named(1), named(2), ("alpha", origin.alpha as f32)]
    });
    let (args, alpha) = color_fn::modern_args(inner, names.as_ref().map_or(&[], |n| &n[..]))?;
    let mut components = [None; 3];
    for (i, arg) in args.into_iter().enumerate() {
        let is_hue = hue == Some(i);
        let v = match arg {
            Arg::None => continue,
            Arg::Degrees(d) if is_hue => d as f64,
            Arg::Number(n) if is_hue => n as f64,
            Arg::Percent(p) if !is_hue => p as f64 / 100.0 * channels[i].1,
            Arg::Number(n) if !is_hue => n as f64 / unit,
            _ => return None,
        };
        components[i] = Some(if v.is_nan() { 0.0 } else { v });
    }
    // Lightness and chroma hold to their ranges.
    let hold = |c: &mut Option<f64>, min: f64, max: f64| *c = c.map(|v| v.clamp(min, max));
    match space {
        Space::Lab | Space::Oklab => hold(&mut components[0], 0.0, channels[0].1),
        Space::Lch | Space::Oklch => {
            hold(&mut components[0], 0.0, channels[0].1);
            hold(&mut components[1], 0.0, f64::MAX);
        }
        _ => {}
    }
    let alpha = match alpha {
        Some(Arg::Number(n)) => n as f64,
        Some(Arg::Percent(p)) => p as f64 / 100.0,
        Some(Arg::None) => 0.0,
        Some(Arg::Degrees(_)) => return None,
        None => origin.map_or(1.0, |o| o.alpha),
    };
    let alpha = if alpha.is_nan() { 0.0 } else { alpha.clamp(0.0, 1.0) };
    Some(Wide { space, components, alpha })
}

/// Where the first token of `s` ends: whitespace outside parentheses.
fn first_token_end(s: &str) -> usize {
    let mut depth = 0i32;
    s.char_indices()
        .find(|&(_, c)| {
            depth += i32::from(c == '(') - i32::from(c == ')');
            depth == 0 && c.is_whitespace()
        })
        .map_or(s.len(), |(i, _)| i)
}

/// The inside of `color-mix(in <space> [<hue> hue]?, <color> <pct>?,
/// <color> <pct>?)`.
fn parse_color_mix(inner: &str) -> Option<Wide> {
    let args = crate::split_css_function_args(inner);
    let [interp, first, second] = args[..] else {
        return None;
    };
    let interpolation = Interpolation::parse(interp)?;
    let (c1, p1) = color_and_percentage(first)?;
    let (c2, p2) = color_and_percentage(second)?;
    let (p1, p2) = match (p1, p2) {
        (None, None) => (0.5, 0.5),
        (Some(p), None) => (p, 1.0 - p),
        (None, Some(p)) => (1.0 - p, p),
        (Some(a), Some(b)) => (a, b),
    };
    let sum = p1 + p2;
    if sum <= 0.0 {
        return None;
    }
    // Below 100% the result is that much more transparent.
    let mut mixed = Pair::new(interpolation, c1, c2).at(p2 / sum);
    mixed.alpha = (mixed.alpha * sum.min(1.0)).clamp(0.0, 1.0);
    Some(mixed)
}

/// `<color> <percentage>?` or `<percentage> <color>`.
fn color_and_percentage(arg: &str) -> Option<(Wide, Option<f64>)> {
    let arg = arg.trim();
    let percentage = |token: &str| -> Option<f64> {
        let p = token.strip_suffix('%')?.parse::<f64>().ok()?;
        (0.0..=100.0).contains(&p).then_some(p / 100.0)
    };
    // The percentage is the last or the first top-level token.
    if let Some(at) = arg.rfind(|c: char| c.is_whitespace()) {
        let (head, tail) = (arg[..at].trim(), arg[at..].trim());
        if !tail.contains(')') {
            if let Some(p) = percentage(tail) {
                return Some((Wide::parse(head)?, Some(p)));
            }
        }
    }
    if let Some(at) = arg.find(|c: char| c.is_whitespace()) {
        let (head, tail) = (arg[..at].trim(), arg[at..].trim());
        if let Some(p) = percentage(head) {
            return Some((Wide::parse(tail)?, Some(p)));
        }
    }
    Some((Wide::parse(arg)?, None))
}

impl Pair {
    fn new(how: Interpolation, c1: Wide, c2: Wide) -> Pair {
        let Interpolation { space, method } = how;
        let mut x = c1.to_space(space);
        let mut y = c2.to_space(space);
        // A missing component takes the other colour's (css-color-4 §12.2).
        for i in 0..3 {
            match (x[i], y[i]) {
                (None, Some(v)) => x[i] = Some(v),
                (Some(v), None) => y[i] = Some(v),
                _ => {}
            }
        }
        let mut from = x.map(|v| v.unwrap_or(0.0));
        let mut to = y.map(|v| v.unwrap_or(0.0));
        if let Some(hue) = space.hue_index() {
            (from[hue], to[hue]) = fix_hues(from[hue], to[hue], method);
        }
        Pair { space, from, to, alphas: (c1.alpha, c2.alpha) }
    }

    /// The colour at `t`, premultiplied (css-color-4 §12.3).
    fn at(&self, t: f64) -> Wide {
        let (a1, a2) = self.alphas;
        let alpha = a1 + (a2 - a1) * t;
        let hue = self.space.hue_index();
        let components = [0, 1, 2].map(|i| {
            let (x, y) = (self.from[i], self.to[i]);
            Some(if Some(i) == hue {
                (x + (y - x) * t).rem_euclid(360.0)
            } else if alpha > 0.0 {
                (x * a1 + (y * a2 - x * a1) * t) / alpha
            } else {
                x + (y - x) * t
            })
        });
        Wide { space: self.space, components, alpha }
    }
}

fn fix_hues(h1: f64, h2: f64, method: HueMethod) -> (f64, f64) {
    let (h1, mut h2) = (h1.rem_euclid(360.0), h2.rem_euclid(360.0));
    let d = h2 - h1;
    match method {
        HueMethod::Shorter => {
            if d > 180.0 {
                h2 -= 360.0;
            } else if d < -180.0 {
                h2 += 360.0;
            }
        }
        HueMethod::Longer => {
            if 0.0 < d && d < 180.0 {
                h2 -= 360.0;
            } else if -180.0 < d && d <= 0.0 {
                h2 += 360.0;
            }
        }
        HueMethod::Increasing => {
            if d < 0.0 {
                h2 += 360.0;
            }
        }
        HueMethod::Decreasing => {
            if d > 0.0 {
                h2 -= 360.0;
            }
        }
    }
    (h1, h2)
}

fn to_linear(c: f64) -> f64 {
    if c.abs() <= 0.04045 {
        c / 12.92
    } else {
        c.signum() * ((c.abs() + 0.055) / 1.055).powf(2.4)
    }
}

fn from_linear(c: f64) -> f64 {
    if c.abs() <= 0.0031308 {
        c * 12.92
    } else {
        c.signum() * (1.055 * c.abs().powf(1.0 / 2.4) - 0.055)
    }
}

/// The epsilon below which a polar colour's hue is powerless.
const ACHROMATIC: f64 = 1e-6;

/// `v` in `from`, as components of `space`.
fn to_space(space: Space, from: Space, v: [f64; 3]) -> Components {
    // Not through XYZ where both are plain sRGB maths: it would cost digits.
    let lin = match from {
        Space::Srgb => v.map(to_linear),
        Space::SrgbLinear => v,
        Space::Hsl => hsl_to_srgb(v).map(to_linear),
        Space::Hwb => hwb_to_srgb(v).map(to_linear),
        _ => apply(&XYZ_SRGB, to_xyz(from, v)),
    };
    let polar = |[l, a, b]: [f64; 3], floor: f64| {
        let chroma = a.hypot(b);
        let hue = (chroma > floor).then(|| b.atan2(a).to_degrees().rem_euclid(360.0));
        [Some(l), Some(chroma), hue]
    };
    let xyz = || match from {
        Space::Srgb | Space::SrgbLinear | Space::Hsl | Space::Hwb => apply(&SRGB_XYZ, lin),
        _ => to_xyz(from, v),
    };
    match space {
        Space::Srgb => lin.map(from_linear).map(Some),
        Space::SrgbLinear => lin.map(Some),
        Space::DisplayP3 => apply(&XYZ_P3, xyz()).map(from_linear).map(Some),
        Space::A98 => apply(&XYZ_A98, xyz())
            .map(|c| c.signum() * c.abs().powf(256.0 / 563.0))
            .map(Some),
        Space::ProPhoto => apply(&XYZ50_PROPHOTO, apply(&D65_TO_D50, xyz()))
            .map(|c| if c.abs() >= 1.0 / 512.0 { c.signum() * c.abs().powf(1.0 / 1.8) } else { 16.0 * c })
            .map(Some),
        Space::Rec2020 => apply(&XYZ_REC2020, xyz())
            .map(|c| {
                let (a, b) = REC2020_CURVE;
                if c.abs() > b { c.signum() * (a * c.abs().powf(0.45) - (a - 1.0)) } else { 4.5 * c }
            })
            .map(Some),
        Space::Xyz => xyz().map(Some),
        Space::XyzD50 => apply(&D65_TO_D50, xyz()).map(Some),
        Space::Lab => xyz50_to_lab(apply(&D65_TO_D50, xyz())).map(Some),
        Space::Lch => polar(xyz50_to_lab(apply(&D65_TO_D50, xyz())), 0.0015),
        Space::Oklab => xyz_to_oklab(xyz()).map(Some),
        Space::Oklch => polar(xyz_to_oklab(xyz()), ACHROMATIC * 100.0),
        Space::Hsl => srgb_to_hsl(lin.map(from_linear)),
        Space::Hwb => {
            let srgb = lin.map(from_linear);
            let [hue, _, _] = srgb_to_hsl(srgb);
            let (min, max) = (srgb[0].min(srgb[1]).min(srgb[2]), srgb[0].max(srgb[1]).max(srgb[2]));
            [hue, Some(min), Some(1.0 - max)]
        }
    }
}

/// `v` in `space`, as gamma-encoded sRGB; outside 0..1 when out of gamut.
fn from_space(space: Space, v: [f64; 3]) -> [f64; 3] {
    match space {
        Space::Srgb => v,
        Space::SrgbLinear => v.map(from_linear),
        Space::Hsl => hsl_to_srgb(v),
        Space::Hwb => hwb_to_srgb(v),
        _ => apply(&XYZ_SRGB, to_xyz(space, v)).map(from_linear),
    }
}

/// `v` in a space that is not an sRGB one, as XYZ (D65).
fn to_xyz(space: Space, v: [f64; 3]) -> [f64; 3] {
    let rectangular = |[l, chroma, hue]: [f64; 3]| {
        let (s, c) = hue.to_radians().sin_cos();
        [l, chroma * c, chroma * s]
    };
    match space {
        Space::DisplayP3 => apply(&P3_XYZ, v.map(to_linear)),
        Space::A98 => apply(&A98_XYZ, v.map(|c| c.signum() * c.abs().powf(563.0 / 256.0))),
        Space::ProPhoto => apply(
            &D50_TO_D65,
            apply(
                &PROPHOTO_XYZ50,
                v.map(|c| if c.abs() <= 16.0 / 512.0 { c / 16.0 } else { c.signum() * c.abs().powf(1.8) }),
            ),
        ),
        Space::Rec2020 => {
            let (a, b) = REC2020_CURVE;
            let line = |c: f64| {
                if c.abs() < b * 4.5 { c / 4.5 } else { c.signum() * ((c.abs() + a - 1.0) / a).powf(1.0 / 0.45) }
            };
            apply(&REC2020_XYZ, v.map(line))
        }
        Space::Xyz => v,
        Space::XyzD50 => apply(&D50_TO_D65, v),
        Space::Lab => apply(&D50_TO_D65, lab_to_xyz50(v)),
        Space::Lch => apply(&D50_TO_D65, lab_to_xyz50(rectangular(v))),
        Space::Oklab => oklab_to_xyz(v),
        Space::Oklch => oklab_to_xyz(rectangular(v)),
        Space::Srgb | Space::SrgbLinear | Space::Hsl | Space::Hwb => {
            apply(&SRGB_XYZ, from_space(space, v).map(to_linear))
        }
    }
}

// The matrices are css-color-4 §18's.
const SRGB_XYZ: Matrix = [
    [0.41239079926595934, 0.357584339383878, 0.1804807884018343],
    [0.21263900587151027, 0.715168678767756, 0.07219231536073371],
    [0.01933081871559182, 0.11919477979462598, 0.9505321522496607],
];
const P3_XYZ: Matrix = [
    [0.4865709486482162, 0.26566769316909306, 0.1982172852343625],
    [0.2289745640697488, 0.6917385218365064, 0.079286914093745],
    [0.0, 0.04511338185890264, 1.043944368900976],
];
const A98_XYZ: Matrix = [
    [0.5766690429101305, 0.1855582379065463, 0.1882286462349947],
    [0.29734497525053605, 0.6273635662554661, 0.07529145849399788],
    [0.02703136138641234, 0.07068885253582723, 0.9913375368376388],
];
const PROPHOTO_XYZ50: Matrix = [
    [0.7977666449006423, 0.13518129740053308, 0.0313477341283922],
    [0.2880748288194013, 0.711835234241873, 0.00008993693872564],
    [0.0, 0.0, 0.8251046025104602],
];
const REC2020_XYZ: Matrix = [
    [0.6369580483012914, 0.14461690358620832, 0.1688809751641721],
    [0.2627002120112671, 0.6779980715188708, 0.05930171646986196],
    [0.0, 0.028072693049087428, 1.060985057710791],
];
const D65_TO_D50: Matrix = [
    [1.0479297925449969, 0.022946870601609652, -0.05019226628920524],
    [0.02962780877005599, 0.9904344267538799, -0.017073799063418826],
    [-0.009243040646204504, 0.015055191490298152, 0.7518742814281371],
];
const D50_TO_D65: Matrix = [
    [0.955473421488075, -0.02309845494876471, 0.06325924320057072],
    [-0.0283697093338637, 1.0099953980813041, 0.021041441191917323],
    [0.012314014864481998, -0.020507649298898964, 1.330365926242124],
];
const REC2020_CURVE: (f64, f64) = (1.09929682680944, 0.018053968510807);

fn apply(m: &Matrix, v: [f64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|r| m[r][0] * v[0] + m[r][1] * v[1] + m[r][2] * v[2])
}

const XYZ_SRGB: Matrix = invert(&SRGB_XYZ);
const XYZ_P3: Matrix = invert(&P3_XYZ);
const XYZ_A98: Matrix = invert(&A98_XYZ);
const XYZ50_PROPHOTO: Matrix = invert(&PROPHOTO_XYZ50);
const XYZ_REC2020: Matrix = invert(&REC2020_XYZ);

const fn invert(m: &Matrix) -> Matrix {
    const fn minor(m: &Matrix, r: usize, c: usize) -> f64 {
        let (r1, r2) = ((r + 1) % 3, (r + 2) % 3);
        let (c1, c2) = ((c + 1) % 3, (c + 2) % 3);
        m[r1][c1] * m[r2][c2] - m[r1][c2] * m[r2][c1]
    }
    let det = m[0][0] * minor(m, 0, 0) + m[0][1] * minor(m, 0, 1) + m[0][2] * minor(m, 0, 2);
    let mut out = [[0.0; 3]; 3];
    let mut i = 0;
    while i < 9 {
        out[i / 3][i % 3] = minor(m, i % 3, i / 3) / det;
        i += 1;
    }
    out
}

const WHITE_D50: [f64; 3] = [0.3457 / 0.3585, 1.0, (1.0 - 0.3457 - 0.3585) / 0.3585];
const LAB_EPSILON: f64 = 216.0 / 24389.0;
const LAB_KAPPA: f64 = 24389.0 / 27.0;

fn xyz50_to_lab(xyz: [f64; 3]) -> [f64; 3] {
    let f = [0, 1, 2].map(|i| {
        let v = xyz[i] / WHITE_D50[i];
        if v > LAB_EPSILON { v.cbrt() } else { (LAB_KAPPA * v + 16.0) / 116.0 }
    });
    [116.0 * f[1] - 16.0, 500.0 * (f[0] - f[1]), 200.0 * (f[1] - f[2])]
}

fn lab_to_xyz50([l, a, b]: [f64; 3]) -> [f64; 3] {
    let y = (l + 16.0) / 116.0;
    let (x, z) = (a / 500.0 + y, y - b / 200.0);
    let cube = |v: f64| if v.powi(3) > LAB_EPSILON { v.powi(3) } else { (116.0 * v - 16.0) / LAB_KAPPA };
    let luminance = if l > LAB_KAPPA * LAB_EPSILON { y.powi(3) } else { l / LAB_KAPPA };
    [cube(x) * WHITE_D50[0], luminance * WHITE_D50[1], cube(z) * WHITE_D50[2]]
}

fn xyz_to_oklab([x, y, z]: [f64; 3]) -> [f64; 3] {
    let l = (0.819022437996703 * x + 0.3619062600528904 * y - 0.1288737815209879 * z).cbrt();
    let m = (0.0329836539323885 * x + 0.9292868615863434 * y + 0.0361446663506424 * z).cbrt();
    let s = (0.0481771893596242 * x + 0.2642395317527308 * y + 0.6335478284694309 * z).cbrt();
    [
        0.210454268309314 * l + 0.7936177747023054 * m - 0.0040720430116193 * s,
        1.9779985324311684 * l - 2.42859224204858 * m + 0.450593709617411 * s,
        0.0259040424655478 * l + 0.7827717124575296 * m - 0.8086757549230774 * s,
    ]
}

fn oklab_to_xyz([ll, a, b]: [f64; 3]) -> [f64; 3] {
    let l = (ll + 0.3963377773761749 * a + 0.2158037573099136 * b).powi(3);
    let m = (ll - 0.1055613458156586 * a - 0.0638541728258133 * b).powi(3);
    let s = (ll - 0.0894841775298119 * a - 1.2914855480194092 * b).powi(3);
    [
        1.2268798758459243 * l - 0.5578149944602171 * m + 0.2813910456659647 * s,
        -0.0405757452148008 * l + 1.112286803280317 * m - 0.0717110580655164 * s,
        -0.0763729366746601 * l - 0.4214933324022432 * m + 1.5869240198367816 * s,
    ]
}

/// sRGB to HSL with hue in degrees and saturation and lightness in 0..1.
fn srgb_to_hsl([r, g, b]: [f64; 3]) -> [Option<f64>; 3] {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    let d = max - min;
    if d < ACHROMATIC {
        return [None, Some(0.0), Some(l)];
    }
    let s = if l == 0.0 || l == 1.0 {
        0.0
    } else {
        (max - l) / l.min(1.0 - l)
    };
    let h = if max == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    [Some(h * 60.0), Some(s), Some(l)]
}

fn hsl_to_srgb([h, s, l]: [f64; 3]) -> [f64; 3] {
    let f = |n: f64| {
        let k = (n + h / 30.0).rem_euclid(12.0);
        let a = s * l.min(1.0 - l);
        l - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
    };
    [f(0.0), f(8.0), f(4.0)]
}

fn hwb_to_srgb([h, w, b]: [f64; 3]) -> [f64; 3] {
    if w + b >= 1.0 {
        return [w / (w + b); 3];
    }
    hsl_to_srgb([h, 1.0, 0.5]).map(|c| c * (1.0 - w - b) + w)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rgba(c: Color) -> (u8, u8, u8, f32) {
        (c.r, c.g, c.b, (c.a * 1000.0).round() / 1000.0)
    }

    #[test]
    fn color_mix_mixes_in_the_named_space() {
        let mix = |v: &str| parse_color(v).map(rgba);
        // The reduced page's boxes.
        assert_eq!(
            mix("color-mix(in oklab, green, green)"),
            Some((0, 128, 0, 1.0))
        );
        assert_eq!(
            mix("color-mix(in oklab, green 50%, transparent)"),
            Some((0, 128, 0, 0.5)),
            "transparent mixes premultiplied"
        );
        // From the css-color-4 conversions (srgb, linear, oklab, oklch, hsl).
        assert_eq!(
            mix("color-mix(in srgb, red, blue)"),
            Some((128, 0, 128, 1.0))
        );
        assert_eq!(
            mix("color-mix(in srgb, red 25%, blue)"),
            Some((64, 0, 191, 1.0))
        );
        assert_eq!(
            mix("color-mix(in srgb, 25% red, blue)"),
            Some((64, 0, 191, 1.0))
        );
        assert_eq!(
            mix("color-mix(in oklab, red, blue)"),
            Some((140, 83, 162, 1.0))
        );
        assert_eq!(
            mix("color-mix(in srgb-linear, red, blue)"),
            Some((188, 0, 188, 1.0))
        );
        assert_eq!(
            mix("color-mix(in oklch, red, blue)"),
            Some((186, 0, 194, 1.0))
        );
        assert_eq!(
            mix("color-mix(in hsl, red, blue)"),
            Some((255, 0, 255, 1.0))
        );
        assert_eq!(
            mix("color-mix(in hsl longer hue, red, blue)"),
            Some((0, 255, 0, 1.0))
        );
        // Percentages under 100% scale the alpha.
        assert_eq!(
            mix("color-mix(in srgb, red 20%, blue 30%)"),
            Some((102, 0, 153, 0.5))
        );
        // A colour inside, and nested.
        assert_eq!(
            mix("color-mix(in srgb, color-mix(in srgb, red, red), blue)"),
            Some((128, 0, 128, 1.0))
        );
        for bad in [
            "color-mix(in srgb, red)",
            "color-mix(srgb, red, blue)",
            "color-mix(in nowhere, red, blue)",
            "color-mix(in srgb, red 0%, blue 0%)",
            "color-mix(in srgb, red 120%, blue)",
            "color-mix(in srgb longer hue, red, blue)",
            "color-mix(in srgb, currentcolor, blue)",
        ] {
            assert_eq!(mix(bad), None, "{bad}");
        }
    }
}
