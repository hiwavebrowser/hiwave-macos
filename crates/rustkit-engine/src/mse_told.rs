//! What an attached MediaSource last told its element (web_mse.js `__rk.mseStatus`). A playing element looks at
//! it at every step, and the page's script is asked again only when the answer may be another
//! ([`rustkit_bindings::DomBindings::mse_at`]).

use serde_json::Value;

/// The source's revision, and whether the element held it, when it was asked.
pub(crate) type Asked = (u64, bool);

pub(crate) struct Told {
    asked: Option<Asked>,
    /// Every init segment came.
    pub(crate) init: bool,
    /// `readyState` is "ended".
    pub(crate) ended: bool,
    pub(crate) duration: Option<f64>,
    /// Of the video.
    pub(crate) size: Option<(u32, u32)>,
    pub(crate) buffered: Vec<(f64, f64)>,
    pub(crate) seekable: Vec<(f64, f64)>,
    /// How long before buffered data a position still plays it (`mse::range_at`).
    pub(crate) near: f64,
}

#[cfg(test)]
thread_local! {
    /// Tests: how many answers were read.
    pub(crate) static ANSWERS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

impl Told {
    /// `None` where it is no status: the MediaSource is detached.
    pub(crate) fn read(asked: Option<Asked>, status: &str) -> Option<Told> {
        #[cfg(test)]
        ANSWERS.with(|n| n.set(n.get() + 1));
        let status: Value = serde_json::from_str(status).ok()?;
        let duration = match &status["duration"] {
            Value::String(s) if s == "Infinity" => Some(f64::INFINITY),
            v => v.as_f64(),
        };
        let span = |r: &Value| Some((r.get(0)?.as_f64()?, r.get(1)?.as_f64()?));
        let buffered: Vec<(f64, f64)> = status["buffered"].as_array().into_iter().flatten().filter_map(span).collect();
        // MSE §2.4.4: the whole of it, or with no end as far as there is data.
        let end = duration.filter(|d| d.is_finite()).or(buffered.last().map(|r| r.1));
        let size = |v: &Value| Some((v.get(0)?.as_u64()? as u32, v.get(1)?.as_u64()? as u32));
        Some(Told {
            asked,
            init: status["init"].as_bool().unwrap_or(false),
            ended: status["state"].as_str() == Some("ended"),
            duration,
            size: size(&status["video"]),
            seekable: end.map(|end| (0.0, end)).into_iter().collect(),
            buffered,
            near: status["near"].as_f64().unwrap_or(0.0),
        })
    }

    /// Whether `now` would bring the same answer.
    pub(crate) fn holds(&self, now: Option<Asked>) -> bool {
        now.is_some() && self.asked == now
    }
}
