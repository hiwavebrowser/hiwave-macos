//! The proleptic Gregorian calendar: a day's number since 1970-01-01, and its year, month and day.
//!
//! Counted in eras of 400 years, which all have the same 146,097 days, with years that begin in March, so that the day
//! a leap year adds is the last of its year. A month's first day in such a year is `(153 * m + 2) / 5`: the lengths
//! from March on repeat 31, 30, 31, 30, 31, which is 153 days in five months.

pub(super) const DAY: i64 = 86_400_000;
const ERA: i64 = 146_097;
/// Days from 0000-03-01 to 1970-01-01.
const TO_1970: i64 = 719_468;

/// The number of day `day` of `month` (1 to 12). The day may be any: the 31st of a shorter month is in the next one.
pub(super) fn day_number(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let (era, of_era) = (year.div_euclid(400), year.rem_euclid(400));
    let from_march = (month + 9) % 12;
    era * ERA + of_era * 365 + of_era / 4 - of_era / 100 + (153 * from_march + 2) / 5 + day - 1 - TO_1970
}

/// The year, the month (1 to 12) and the day of the month of a day's number.
pub(super) fn year_month_day(number: i64) -> (i64, i64, i64) {
    let number = number + TO_1970;
    let (era, of_era) = (number.div_euclid(ERA), number.rem_euclid(ERA));
    // Without the leap days before it, a day's place in the era gives its year by a plain division.
    let year = (of_era - of_era / 1_460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let from_march = (5 * of_year + 2) / 153;
    let day = of_year - (153 * from_march + 2) / 5 + 1;
    let month = (from_march + 2) % 12 + 1;
    (era * 400 + year + i64::from(month <= 2), month, day)
}

/// 0 for Sunday.
pub(super) fn weekday(number: i64) -> i64 {
    (number + 4).rem_euclid(7)
}

pub(super) fn is_leap(year: i64) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_day_of_nine_centuries_follows_the_one_before() {
        let (mut year, mut month, mut day) = (1600, 1, 1);
        let first = day_number(year, month, day);
        assert_eq!((first, weekday(first)), (-135_140, 6));
        for number in first..first + 330_000 {
            assert_eq!(year_month_day(number), (year, month, day));
            assert_eq!(day_number(year, month, day), number);
            let length = match month {
                2 => 28 + i64::from(is_leap(year)),
                4 | 6 | 9 | 11 => 30,
                _ => 31,
            };
            day += 1;
            if day > length {
                (day, month) = (1, month + 1);
            }
            if month > 12 {
                (month, year) = (1, year + 1);
            }
        }
    }

    #[test]
    fn the_ends_of_time() {
        assert_eq!((year_month_day(0), weekday(0)), ((1970, 1, 1), 4));
        assert_eq!(year_month_day(100_000_000), (275_760, 9, 13));
        assert_eq!(year_month_day(-100_000_000), (-271_821, 4, 20));
        assert_eq!(day_number(0, 1, 1), -719_528);
    }
}
