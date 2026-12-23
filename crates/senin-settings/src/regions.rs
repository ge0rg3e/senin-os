use std::{env, fs, io, path::PathBuf};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    pub code: &'static str,
    pub name: &'static str,
    pub format: u8,
}

const fn region(code: &'static str, name: &'static str, format: u8) -> Region {
    Region { code, name, format }
}

// ISO 3166-1 territories, English names from ICU 78. Map numeric Gregorian
// dates to Senin's existing wire formats by field order and separator.
// Persist the territory code, never the position in this alphabetical list.
pub const REGIONS: &[Region] = &[
    region("AF", "Afghanistan", 0),
    region("AX", "Åland Islands", 3),
    region("AL", "Albania", 1),
    region("DZ", "Algeria", 2),
    region("AS", "American Samoa", 0),
    region("AD", "Andorra", 2),
    region("AO", "Angola", 2),
    region("AI", "Anguilla", 2),
    region("AQ", "Antarctica", 0),
    region("AG", "Antigua & Barbuda", 2),
    region("AR", "Argentina", 2),
    region("AM", "Armenia", 1),
    region("AW", "Aruba", 2),
    region("AU", "Australia", 2),
    region("AT", "Austria", 1),
    region("AZ", "Azerbaijan", 1),
    region("BS", "Bahamas", 2),
    region("BH", "Bahrain", 2),
    region("BD", "Bangladesh", 2),
    region("BB", "Barbados", 2),
    region("BY", "Belarus", 1),
    region("BE", "Belgium", 2),
    region("BZ", "Belize", 2),
    region("BJ", "Benin", 2),
    region("BM", "Bermuda", 2),
    region("BT", "Bhutan", 3),
    region("BO", "Bolivia", 2),
    region("BA", "Bosnia & Herzegovina", 1),
    region("BW", "Botswana", 2),
    region("BV", "Bouvet Island", 1),
    region("BR", "Brazil", 2),
    region("IO", "British Indian Ocean Territory", 2),
    region("VG", "British Virgin Islands", 2),
    region("BN", "Brunei", 2),
    region("BG", "Bulgaria", 1),
    region("BF", "Burkina Faso", 2),
    region("BI", "Burundi", 2),
    region("KH", "Cambodia", 2),
    region("CM", "Cameroon", 2),
    region("CA", "Canada", 3),
    region("CV", "Cape Verde", 2),
    region("BQ", "Caribbean Netherlands", 0),
    region("KY", "Cayman Islands", 2),
    region("CF", "Central African Republic", 3),
    region("TD", "Chad", 2),
    region("CL", "Chile", 2),
    region("CN", "China", 3),
    region("CX", "Christmas Island", 2),
    region("CC", "Cocos (Keeling) Islands", 2),
    region("CO", "Colombia", 2),
    region("KM", "Comoros", 2),
    region("CG", "Congo - Brazzaville", 2),
    region("CD", "Congo - Kinshasa", 2),
    region("CK", "Cook Islands", 2),
    region("CR", "Costa Rica", 2),
    region("CI", "Côte d’Ivoire", 2),
    region("HR", "Croatia", 1),
    region("CU", "Cuba", 2),
    region("CW", "Curaçao", 0),
    region("CY", "Cyprus", 2),
    region("CZ", "Czechia", 1),
    region("DK", "Denmark", 1),
    region("DJ", "Djibouti", 2),
    region("DM", "Dominica", 2),
    region("DO", "Dominican Republic", 2),
    region("EC", "Ecuador", 2),
    region("EG", "Egypt", 2),
    region("SV", "El Salvador", 2),
    region("GQ", "Equatorial Guinea", 2),
    region("ER", "Eritrea", 0),
    region("EE", "Estonia", 1),
    region("SZ", "Eswatini", 2),
    region("ET", "Ethiopia", 2),
    region("FK", "Falkland Islands", 2),
    region("FO", "Faroe Islands", 1),
    region("FJ", "Fiji", 2),
    region("FI", "Finland", 1),
    region("FR", "France", 2),
    region("GF", "French Guiana", 2),
    region("PF", "French Polynesia", 2),
    region("TF", "French Southern Territories", 2),
    region("GA", "Gabon", 2),
    region("GM", "Gambia", 2),
    region("GE", "Georgia", 1),
    region("DE", "Germany", 1),
    region("GH", "Ghana", 3),
    region("GI", "Gibraltar", 2),
    region("GR", "Greece", 2),
    region("GL", "Greenland", 3),
    region("GD", "Grenada", 2),
    region("GP", "Guadeloupe", 2),
    region("GU", "Guam", 0),
    region("GT", "Guatemala", 2),
    region("GG", "Guernsey", 2),
    region("GN", "Guinea", 2),
    region("GW", "Guinea-Bissau", 2),
    region("GY", "Guyana", 2),
    region("HT", "Haiti", 0),
    region("HM", "Heard & McDonald Islands", 0),
    region("HN", "Honduras", 2),
    region("HK", "Hong Kong SAR China", 2),
    region("HU", "Hungary", 3),
    region("IS", "Iceland", 1),
    region("IN", "India", 2),
    region("ID", "Indonesia", 2),
    region("IR", "Iran", 3),
    region("IQ", "Iraq", 2),
    region("IE", "Ireland", 2),
    region("IM", "Isle of Man", 2),
    region("IL", "Israel", 1),
    region("IT", "Italy", 2),
    region("JM", "Jamaica", 2),
    region("JP", "Japan", 3),
    region("JE", "Jersey", 2),
    region("JO", "Jordan", 2),
    region("KZ", "Kazakhstan", 1),
    region("KE", "Kenya", 2),
    region("KI", "Kiribati", 2),
    region("KW", "Kuwait", 2),
    region("KG", "Kyrgyzstan", 3),
    region("LA", "Laos", 2),
    region("LV", "Latvia", 1),
    region("LB", "Lebanon", 2),
    region("LS", "Lesotho", 3),
    region("LR", "Liberia", 2),
    region("LY", "Libya", 2),
    region("LI", "Liechtenstein", 1),
    region("LT", "Lithuania", 3),
    region("LU", "Luxembourg", 2),
    region("MO", "Macao SAR China", 2),
    region("MG", "Madagascar", 3),
    region("MW", "Malawi", 2),
    region("MY", "Malaysia", 2),
    region("MV", "Maldives", 0),
    region("ML", "Mali", 2),
    region("MT", "Malta", 2),
    region("MH", "Marshall Islands", 0),
    region("MQ", "Martinique", 2),
    region("MR", "Mauritania", 2),
    region("MU", "Mauritius", 2),
    region("YT", "Mayotte", 2),
    region("MX", "Mexico", 2),
    region("FM", "Micronesia", 2),
    region("MD", "Moldova", 1),
    region("MC", "Monaco", 2),
    region("MN", "Mongolia", 3),
    region("ME", "Montenegro", 1),
    region("MS", "Montserrat", 2),
    region("MA", "Morocco", 2),
    region("MZ", "Mozambique", 2),
    region("MM", "Myanmar (Burma)", 2),
    region("NA", "Namibia", 3),
    region("NR", "Nauru", 2),
    region("NP", "Nepal", 3),
    region("NL", "Netherlands", 2),
    region("NC", "New Caledonia", 2),
    region("NZ", "New Zealand", 2),
    region("NI", "Nicaragua", 2),
    region("NE", "Niger", 3),
    region("NG", "Nigeria", 2),
    region("NU", "Niue", 2),
    region("NF", "Norfolk Island", 2),
    region("KP", "North Korea", 3),
    region("MK", "North Macedonia", 1),
    region("MP", "Northern Mariana Islands", 0),
    region("NO", "Norway", 1),
    region("OM", "Oman", 2),
    region("PK", "Pakistan", 2),
    region("PW", "Palau", 0),
    region("PS", "Palestinian Territories", 2),
    region("PA", "Panama", 0),
    region("PG", "Papua New Guinea", 0),
    region("PY", "Paraguay", 0),
    region("PE", "Peru", 2),
    region("PH", "Philippines", 0),
    region("PN", "Pitcairn Islands", 2),
    region("PL", "Poland", 1),
    region("PT", "Portugal", 2),
    region("PR", "Puerto Rico", 0),
    region("QA", "Qatar", 2),
    region("RE", "Réunion", 2),
    region("RO", "Romania", 1),
    region("RU", "Russia", 1),
    region("RW", "Rwanda", 3),
    region("WS", "Samoa", 0),
    region("SM", "San Marino", 2),
    region("ST", "São Tomé & Príncipe", 2),
    region("SA", "Saudi Arabia", 2),
    region("SN", "Senegal", 2),
    region("RS", "Serbia", 1),
    region("SC", "Seychelles", 2),
    region("SL", "Sierra Leone", 2),
    region("SG", "Singapore", 2),
    region("SX", "Sint Maarten", 2),
    region("SK", "Slovakia", 1),
    region("SI", "Slovenia", 1),
    region("SB", "Solomon Islands", 2),
    region("SO", "Somalia", 2),
    region("ZA", "South Africa", 3),
    region("GS", "South Georgia & South Sandwich Islands", 2),
    region("KR", "South Korea", 3),
    region("SS", "South Sudan", 2),
    region("ES", "Spain", 2),
    region("LK", "Sri Lanka", 3),
    region("BL", "St. Barthélemy", 2),
    region("SH", "St. Helena", 2),
    region("KN", "St. Kitts & Nevis", 2),
    region("LC", "St. Lucia", 2),
    region("MF", "St. Martin", 2),
    region("PM", "St. Pierre & Miquelon", 2),
    region("VC", "St. Vincent & Grenadines", 2),
    region("SD", "Sudan", 2),
    region("SR", "Suriname", 2),
    region("SJ", "Svalbard & Jan Mayen", 1),
    region("SE", "Sweden", 3),
    region("CH", "Switzerland", 1),
    region("SY", "Syria", 2),
    region("TW", "Taiwan", 3),
    region("TJ", "Tajikistan", 2),
    region("TZ", "Tanzania", 2),
    region("TH", "Thailand", 2),
    region("TL", "Timor-Leste", 2),
    region("TG", "Togo", 2),
    region("TK", "Tokelau", 0),
    region("TO", "Tonga", 2),
    region("TT", "Trinidad & Tobago", 2),
    region("TN", "Tunisia", 2),
    region("TR", "Türkiye", 1),
    region("TM", "Turkmenistan", 1),
    region("TC", "Turks & Caicos Islands", 2),
    region("TV", "Tuvalu", 0),
    region("UM", "U.S. Outlying Islands", 0),
    region("VI", "U.S. Virgin Islands", 0),
    region("UG", "Uganda", 2),
    region("UA", "Ukraine", 1),
    region("AE", "United Arab Emirates", 2),
    region("GB", "United Kingdom", 2),
    region("US", "United States", 0),
    region("UY", "Uruguay", 2),
    region("UZ", "Uzbekistan", 2),
    region("VU", "Vanuatu", 0),
    region("VA", "Vatican City", 2),
    region("VE", "Venezuela", 2),
    region("VN", "Vietnam", 2),
    region("WF", "Wallis & Futuna", 2),
    region("EH", "Western Sahara", 2),
    region("YE", "Yemen", 2),
    region("ZM", "Zambia", 2),
    region("ZW", "Zimbabwe", 3),
    region("iso", "ISO 8601", 3),
    region("short", "Short date", 4),
];

fn path() -> io::Result<PathBuf> {
    env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".config")))
        .map(|dir| dir.join("senin/region"))
        .ok_or_else(|| io::Error::other("Missing config directory"))
}
pub fn load() -> Option<Region> {
    let code = fs::read_to_string(path().ok()?).ok()?;
    REGIONS.iter().copied().find(|r| r.code == code.trim())
}
pub fn current(saved: Option<Region>, format: u8) -> Region {
    if let Some(region) = saved.filter(|r| r.format == format) {
        return region;
    }
    let code = match format {
        1 => "RO",
        2 => "GB",
        3 => "iso",
        4 => "short",
        _ => "US",
    };
    REGIONS.iter().copied().find(|r| r.code == code).unwrap()
}
impl Region {
    pub fn save(self) -> io::Result<()> {
        let file = path()?;
        fs::create_dir_all(file.parent().unwrap())?;
        let tmp = file.with_extension(format!("{}.tmp", std::process::id()));
        fs::write(&tmp, self.code)?;
        fs::rename(tmp, file)
    }
    pub fn example(self) -> &'static str {
        [
            "12/9/2026",
            "09.12.2026",
            "09/12/2026",
            "2026-12-09",
            "9 Dec",
        ][self.format as usize]
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_territories_have_distinct_codes_and_compatible_formats() {
        let mut codes = std::collections::HashSet::new();
        for r in REGIONS {
            assert!(codes.insert(r.code));
            assert!(senin_display::Setting::DateFormat.accepts(r.format));
            assert_eq!(current(Some(*r), r.format), *r);
        }
        assert_eq!(codes.len(), 251);
        for id in 0..5 {
            assert_eq!(current(None, id).format, id);
        }
    }
}
