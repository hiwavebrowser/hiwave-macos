//! Ordered values measured in Chrome 148. SUPPORTED_VALUES.js checks the complete lists.
//! Keep the longer lists as text so each entry needs no separate pointer and length.
use super::*;

pub(super) fn supported_values_of<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let key = cx.to_units(args.get(0))?;
    let matches = |name: &str| name.encode_utf16().eq(key.iter().copied());
    if matches("currency") {
        return array_of(cx, currency_names::codes());
    }
    if matches("unit") {
        return array_of(cx, style::units());
    }
    for (name, values) in VALUES {
        if matches(name) {
            return array_of(cx, values.split_ascii_whitespace());
        }
    }
    Err(invalid(cx, "Invalid key : ", &key))
}

/// Validates and canonicalizes an IANA or ISO offset time zone identifier (ECMA-402 §6.4).
pub(super) fn canonical_time_zone(input: &str) -> Option<String> {
    if input.is_empty() || !input.is_ascii() {
        return None;
    }
    if let Some(offset) = parse_offset_zone(input) {
        return Some(offset);
    }
    if matches!(
        input.to_ascii_lowercase().as_str(),
        "utc" | "etc/universal" | "etc/zulu" | "universal" | "zulu"
    ) {
        return Some("UTC".to_owned());
    }
    if input.eq_ignore_ascii_case("etc/utc") {
        return Some("Etc/UTC".to_owned());
    }
    if input.eq_ignore_ascii_case("etc/uct") {
        return Some("Etc/UCT".to_owned());
    }
    if input.eq_ignore_ascii_case("etc/gmt") {
        return Some("Etc/GMT".to_owned());
    }
    if matches!(
        input.to_ascii_lowercase().as_str(),
        "gmt" | "etc/gmt+0" | "etc/gmt-0" | "etc/gmt0" | "etc/greenwich" | "gmt+0" | "gmt-0"
            | "gmt0" | "greenwich"
    ) {
        return Some("UTC".to_owned());
    }
    let low = input.to_ascii_lowercase();
    if let Some(rest) = low.strip_prefix("etc/gmt") {
        let sign = rest.as_bytes().first().copied()?;
        if sign == b'+' || sign == b'-' {
            let num: u32 = rest[1..].parse().ok()?;
            let ok = if sign == b'+' { (1..=12).contains(&num) } else { (1..=14).contains(&num) };
            if ok && rest[1..].len() == num.to_string().len() {
                return Some(format!("Etc/GMT{}{num}", sign as char));
            }
        }
        return None;
    }
    const LINKS: [(&str, &str); 20] = [
        ("us/eastern", "America/New_York"),
        ("us/central", "America/Chicago"),
        ("us/mountain", "America/Denver"),
        ("us/pacific", "America/Los_Angeles"),
        ("us/hawaii", "Pacific/Honolulu"),
        ("us/alaska", "America/Anchorage"),
        ("asia/kolkata", "Asia/Calcutta"),
        ("asia/ho_chi_minh", "Asia/Saigon"),
        ("europe/kyiv", "Europe/Kiev"),
        ("america/nuuk", "America/Godthab"),
        ("asia/kathmandu", "Asia/Katmandu"),
        ("asia/yangon", "Asia/Rangoon"),
        ("atlantic/faroe", "Atlantic/Faeroe"),
        ("pacific/kanton", "Pacific/Enderbury"),
        ("pacific/pohnpei", "Pacific/Ponape"),
        ("pacific/chuuk", "Pacific/Truk"),
        ("america/argentina/buenos_aires", "America/Buenos_Aires"),
        ("america/indiana/indianapolis", "America/Indianapolis"),
        ("america/kentucky/louisville", "America/Louisville"),
        ("asia/chongqing", "Asia/Shanghai"),
    ];
    for (alias, target) in LINKS {
        if low == alias {
            return Some(target.to_owned());
        }
    }
    for zone in VALUES[3].1.split_ascii_whitespace() {
        if zone.eq_ignore_ascii_case(input) {
            return Some(zone.to_owned());
        }
    }
    let provider = crate::temporal::tz_provider();
    if let Ok(tz) = temporal_rs::TimeZone::try_from_identifier_str_with_provider(input, &provider) {
        if let Ok(id) = tz.identifier_with_provider(&provider) {
            return Some(id);
        }
    }
    None
}

/// Parses an ISO offset time zone (`±HH:MM`, `±HHMM`, or `±HH`) into canonical `±HH:MM`.
pub(super) fn parse_offset_zone(input: &str) -> Option<String> {
    let b = input.as_bytes();
    if b.len() < 3 || (b[0] != b'+' && b[0] != b'-') {
        return None;
    }
    let (h, m) = match b.len() {
        3 if b[1].is_ascii_digit() && b[2].is_ascii_digit() => (&input[1..3], "00"),
        5 if b[1..5].iter().all(u8::is_ascii_digit) => (&input[1..3], &input[3..5]),
        6 if b[3] == b':' && b[1].is_ascii_digit() && b[2].is_ascii_digit() && b[4].is_ascii_digit() && b[5].is_ascii_digit() => {
            (&input[1..3], &input[4..6])
        }
        _ => return None,
    };
    let hh: u8 = h.parse().ok()?;
    let mm: u8 = m.parse().ok()?;
    if hh > 23 || mm > 59 {
        return None;
    }
    let sign = if hh == 0 && mm == 0 { '+' } else { b[0] as char };
    Some(format!("{sign}{hh:02}:{mm:02}"))
}

const VALUES: [(&str, &str); 4] = [
    ("calendar", "
        buddhist chinese coptic dangi ethioaa ethiopic gregory hebrew indian islamic islamic-civil
        islamic-rgsa islamic-tbla islamic-umalqura iso8601 japanese persian roc"),
    ("collation", "
        compat emoji eor phonebk pinyin searchjl stroke trad unihan zhuyin"),
    ("numberingSystem", "
        adlm ahom arab arabext bali beng bhks brah cakm cham deva diak fullwide gara gong gonm gujr gukh
        guru hanidec hmng hmnp java kali kawi khmr knda krai lana lanatham laoo latn lepc limb mathbold
        mathdbl mathmono mathsanb mathsans mlym modi mong mroo mtei mymr mymrepka mymrpao mymrshan mymrtlng
        nagm newa nkoo olck onao orya osma outlined rohg saur segment shrd sind sinh sora sund sunu takr
        talu tamldec telu thai tibt tirh tnsa tols vaii wara wcho"),
    ("timeZone", "
        Africa/Abidjan Africa/Accra Africa/Addis_Ababa Africa/Algiers Africa/Asmera Africa/Bamako
        Africa/Bangui Africa/Banjul Africa/Bissau Africa/Blantyre Africa/Brazzaville Africa/Bujumbura
        Africa/Cairo Africa/Casablanca Africa/Ceuta Africa/Conakry Africa/Dakar Africa/Dar_es_Salaam
        Africa/Djibouti Africa/Douala Africa/El_Aaiun Africa/Freetown Africa/Gaborone Africa/Harare
        Africa/Johannesburg Africa/Juba Africa/Kampala Africa/Khartoum Africa/Kigali Africa/Kinshasa
        Africa/Lagos Africa/Libreville Africa/Lome Africa/Luanda Africa/Lubumbashi Africa/Lusaka
        Africa/Malabo Africa/Maputo Africa/Maseru Africa/Mbabane Africa/Mogadishu Africa/Monrovia
        Africa/Nairobi Africa/Ndjamena Africa/Niamey Africa/Nouakchott Africa/Ouagadougou Africa/Porto-Novo
        Africa/Sao_Tome Africa/Tripoli Africa/Tunis Africa/Windhoek America/Adak America/Anchorage
        America/Anguilla America/Antigua America/Araguaina America/Argentina/La_Rioja
        America/Argentina/Rio_Gallegos America/Argentina/Salta America/Argentina/San_Juan
        America/Argentina/San_Luis America/Argentina/Tucuman America/Argentina/Ushuaia America/Aruba
        America/Asuncion America/Bahia America/Bahia_Banderas America/Barbados America/Belem America/Belize
        America/Blanc-Sablon America/Boa_Vista America/Bogota America/Boise America/Buenos_Aires
        America/Cambridge_Bay America/Campo_Grande America/Cancun America/Caracas America/Catamarca
        America/Cayenne America/Cayman America/Chicago America/Chihuahua America/Ciudad_Juarez
        America/Coral_Harbour America/Cordoba America/Costa_Rica America/Coyhaique America/Creston
        America/Cuiaba America/Curacao America/Danmarkshavn America/Dawson America/Dawson_Creek
        America/Denver America/Detroit America/Dominica America/Edmonton America/Eirunepe
        America/El_Salvador America/Fort_Nelson America/Fortaleza America/Glace_Bay America/Godthab
        America/Goose_Bay America/Grand_Turk America/Grenada America/Guadeloupe America/Guatemala
        America/Guayaquil America/Guyana America/Halifax America/Havana America/Hermosillo
        America/Indiana/Knox America/Indiana/Marengo America/Indiana/Petersburg America/Indiana/Tell_City
        America/Indiana/Vevay America/Indiana/Vincennes America/Indiana/Winamac America/Indianapolis
        America/Inuvik America/Iqaluit America/Jamaica America/Jujuy America/Juneau
        America/Kentucky/Monticello America/Kralendijk America/La_Paz America/Lima America/Los_Angeles
        America/Louisville America/Lower_Princes America/Maceio America/Managua America/Manaus
        America/Marigot America/Martinique America/Matamoros America/Mazatlan America/Mendoza
        America/Menominee America/Merida America/Metlakatla America/Mexico_City America/Miquelon
        America/Moncton America/Monterrey America/Montevideo America/Montserrat America/Nassau
        America/New_York America/Nome America/Noronha America/North_Dakota/Beulah
        America/North_Dakota/Center America/North_Dakota/New_Salem America/Ojinaga America/Panama
        America/Paramaribo America/Phoenix America/Port-au-Prince America/Port_of_Spain America/Porto_Velho
        America/Puerto_Rico America/Punta_Arenas America/Rankin_Inlet America/Recife America/Regina
        America/Resolute America/Rio_Branco America/Santarem America/Santiago America/Santo_Domingo
        America/Sao_Paulo America/Scoresbysund America/Sitka America/St_Barthelemy America/St_Johns
        America/St_Kitts America/St_Lucia America/St_Thomas America/St_Vincent America/Swift_Current
        America/Tegucigalpa America/Thule America/Tijuana America/Toronto America/Tortola America/Vancouver
        America/Whitehorse America/Winnipeg America/Yakutat Antarctica/Casey Antarctica/Davis
        Antarctica/DumontDUrville Antarctica/Macquarie Antarctica/Mawson Antarctica/McMurdo
        Antarctica/Palmer Antarctica/Rothera Antarctica/Syowa Antarctica/Troll Antarctica/Vostok
        Arctic/Longyearbyen Asia/Aden Asia/Almaty Asia/Amman Asia/Anadyr Asia/Aqtau Asia/Aqtobe
        Asia/Ashgabat Asia/Atyrau Asia/Baghdad Asia/Bahrain Asia/Baku Asia/Bangkok Asia/Barnaul Asia/Beirut
        Asia/Bishkek Asia/Brunei Asia/Calcutta Asia/Chita Asia/Colombo Asia/Damascus Asia/Dhaka Asia/Dili
        Asia/Dubai Asia/Dushanbe Asia/Famagusta Asia/Gaza Asia/Hebron Asia/Hong_Kong Asia/Hovd Asia/Irkutsk
        Asia/Jakarta Asia/Jayapura Asia/Jerusalem Asia/Kabul Asia/Kamchatka Asia/Karachi Asia/Katmandu
        Asia/Khandyga Asia/Krasnoyarsk Asia/Kuala_Lumpur Asia/Kuching Asia/Kuwait Asia/Macau Asia/Magadan
        Asia/Makassar Asia/Manila Asia/Muscat Asia/Nicosia Asia/Novokuznetsk Asia/Novosibirsk Asia/Omsk
        Asia/Oral Asia/Phnom_Penh Asia/Pontianak Asia/Pyongyang Asia/Qatar Asia/Qostanay Asia/Qyzylorda
        Asia/Rangoon Asia/Riyadh Asia/Saigon Asia/Sakhalin Asia/Samarkand Asia/Seoul Asia/Shanghai
        Asia/Singapore Asia/Srednekolymsk Asia/Taipei Asia/Tashkent Asia/Tbilisi Asia/Tehran Asia/Thimphu
        Asia/Tokyo Asia/Tomsk Asia/Ulaanbaatar Asia/Urumqi Asia/Ust-Nera Asia/Vientiane Asia/Vladivostok
        Asia/Yakutsk Asia/Yekaterinburg Asia/Yerevan Atlantic/Azores Atlantic/Bermuda Atlantic/Canary
        Atlantic/Cape_Verde Atlantic/Faeroe Atlantic/Madeira Atlantic/Reykjavik Atlantic/South_Georgia
        Atlantic/St_Helena Atlantic/Stanley Australia/Adelaide Australia/Brisbane Australia/Broken_Hill
        Australia/Darwin Australia/Eucla Australia/Hobart Australia/Lindeman Australia/Lord_Howe
        Australia/Melbourne Australia/Perth Australia/Sydney Europe/Amsterdam Europe/Andorra
        Europe/Astrakhan Europe/Athens Europe/Belgrade Europe/Berlin Europe/Bratislava Europe/Brussels
        Europe/Bucharest Europe/Budapest Europe/Busingen Europe/Chisinau Europe/Copenhagen Europe/Dublin
        Europe/Gibraltar Europe/Guernsey Europe/Helsinki Europe/Isle_of_Man Europe/Istanbul Europe/Jersey
        Europe/Kaliningrad Europe/Kiev Europe/Kirov Europe/Lisbon Europe/Ljubljana Europe/London
        Europe/Luxembourg Europe/Madrid Europe/Malta Europe/Mariehamn Europe/Minsk Europe/Monaco
        Europe/Moscow Europe/Oslo Europe/Paris Europe/Podgorica Europe/Prague Europe/Riga Europe/Rome
        Europe/Samara Europe/San_Marino Europe/Sarajevo Europe/Saratov Europe/Simferopol Europe/Skopje
        Europe/Sofia Europe/Stockholm Europe/Tallinn Europe/Tirane Europe/Ulyanovsk Europe/Vaduz
        Europe/Vatican Europe/Vienna Europe/Vilnius Europe/Volgograd Europe/Warsaw Europe/Zagreb
        Europe/Zurich Indian/Antananarivo Indian/Chagos Indian/Christmas Indian/Cocos Indian/Comoro
        Indian/Kerguelen Indian/Mahe Indian/Maldives Indian/Mauritius Indian/Mayotte Indian/Reunion
        Pacific/Apia Pacific/Auckland Pacific/Bougainville Pacific/Chatham Pacific/Easter Pacific/Efate
        Pacific/Enderbury Pacific/Fakaofo Pacific/Fiji Pacific/Funafuti Pacific/Galapagos Pacific/Gambier
        Pacific/Guadalcanal Pacific/Guam Pacific/Honolulu Pacific/Kiritimati Pacific/Kosrae
        Pacific/Kwajalein Pacific/Majuro Pacific/Marquesas Pacific/Midway Pacific/Nauru Pacific/Niue
        Pacific/Norfolk Pacific/Noumea Pacific/Pago_Pago Pacific/Palau Pacific/Pitcairn Pacific/Ponape
        Pacific/Port_Moresby Pacific/Rarotonga Pacific/Saipan Pacific/Tahiti Pacific/Tarawa
        Pacific/Tongatapu Pacific/Truk Pacific/Wake Pacific/Wallis"),
];
