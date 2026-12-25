//! CAPTURE-SCRIPT-BUDGET (#1495 / #1539): portable charge arithmetic and install pins.
//!
//! Headless `page_script_tests` cover end-to-end WorkCharged / BudgetStop; default Linux `--lib`
//! never asserted that charged units = JS work Δ + laid_elements × layout_units_per_element, or
//! that `charge_load_script_js_in_work` installs those units from `EngineConfig`.

use super::{
    charge_load_script_js_in_work, install_script_js, script_js_layout_units_for_test,
    script_js_unit_ns_for_test, script_work_charge_us, script_work_units_for_execution,
    EngineConfig, SCRIPT_LAYOUT_UNITS_PER_ELEMENT,
};
use std::time::Duration;

#[test]
fn work_units_add_laid_elements_times_the_per_element_rate() {
    assert_eq!(
        script_work_units_for_execution(100, 3, SCRIPT_LAYOUT_UNITS_PER_ELEMENT),
        100 + 3 * SCRIPT_LAYOUT_UNITS_PER_ELEMENT
    );
    assert_eq!(script_work_units_for_execution(0, 0, 160), 0);
    assert_eq!(script_work_units_for_execution(50, 2, 0), 50, "zero layout rate charges JS only");
}

#[test]
fn work_charge_us_is_units_times_unit_ns_in_micros() {
    // parity-capture's 500 ns/unit: 160 units → 80 µs.
    assert_eq!(script_work_charge_us(160, 500), 80);
    assert_eq!(script_work_charge_us(1, 1_000), 1);
    assert_eq!(script_work_charge_us(1, 999), 0, "sub-micro charges truncate");
}

#[test]
fn charge_load_installs_unit_ns_and_layout_units_from_config() {
    let _guard = install_script_js(Duration::from_millis(100), None, false);
    let mut config = EngineConfig::default();
    config.script_budget_unit_ns = Some(500);
    config.script_budget_layout_units_per_element = 40;
    charge_load_script_js_in_work(&config);
    assert_eq!(script_js_unit_ns_for_test(), 500);
    assert_eq!(script_js_layout_units_for_test(), 40);
}

/// REPLAY-INTERRUPT-DEFAULT: with the watchdog on, units still install —
/// the watchdog stops one execution in real time; the units decide whether
/// the next one starts. Wall-clock-only charging when the watchdog is on
/// was the pre-fix path and must not return.
#[test]
fn charge_load_installs_units_even_when_the_watchdog_is_on() {
    let _guard = install_script_js(Duration::from_millis(100), None, true);
    let mut config = EngineConfig::default();
    config.script_budget_unit_ns = Some(500);
    config.script_budget_layout_units_per_element = 40;
    config.interrupt_scripts_at_budget = true;
    charge_load_script_js_in_work(&config);
    assert_eq!(script_js_unit_ns_for_test(), 500);
    assert_eq!(script_js_layout_units_for_test(), 40);
}

#[test]
fn charge_load_stays_wall_clock_without_a_unit_ns() {
    let _guard = install_script_js(Duration::from_millis(100), None, false);
    let config = EngineConfig::default();
    charge_load_script_js_in_work(&config);
    assert_eq!(script_js_unit_ns_for_test(), 0);
    assert_eq!(script_js_layout_units_for_test(), 0);
}
