use std::{
    collections::{HashMap, HashSet},
    net::SocketAddr,
};

use axum::Json;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use tracing::warn;
use volt_server_core::authz::model::ActorContext;

use crate::schema::{ApiState, is_away_from_home, is_remote_request, request_actor};

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
struct LocalizationOptionResponse {
    name: String,
    value: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct CountryInfoResponse {
    name: &'static str,
    display_name: &'static str,
    #[serde(rename = "TwoLetterISORegionName")]
    two_letter_iso_region_name: &'static str,
    #[serde(rename = "ThreeLetterISORegionName")]
    three_letter_iso_region_name: &'static str,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct CultureResponse {
    name: String,
    display_name: String,
    #[serde(rename = "TwoLetterISOLanguageName")]
    two_letter_iso_language_name: String,
    #[serde(rename = "ThreeLetterISOLanguageName")]
    three_letter_iso_language_name: Option<String>,
    #[serde(rename = "ThreeLetterISOLanguageNames")]
    three_letter_iso_language_names: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct ParentalRatingResponse {
    name: &'static str,
    value: Option<i32>,
    rating_score: Option<ParentalRatingScoreResponse>,
}

#[derive(Debug, Serialize)]
struct ParentalRatingScoreResponse {
    score: i32,
    #[serde(rename = "subScore")]
    sub_score: Option<i32>,
}

pub(crate) async fn options_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    let _actor = match first_setup_or_authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    (StatusCode::OK, Json(localization_options())).into_response()
}

pub(crate) async fn countries_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    let _actor = match first_setup_or_authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    (StatusCode::OK, Json(countries())).into_response()
}

pub(crate) async fn cultures_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    let _actor = match first_setup_or_authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    (StatusCode::OK, Json(cultures())).into_response()
}

pub(crate) async fn parental_ratings_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    let _actor = match first_setup_or_authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    (StatusCode::OK, Json(parental_ratings())).into_response()
}

const JELLYFIN_LOCALIZATION_OPTION_VALUES: &[&str] = &[
    "ab", "af", "ar", "ar_SA", "as", "be", "bg-BG", "bn", "br", "bs", "ca", "chr", "cs", "cy",
    "da", "de", "el", "en-GB", "en-US", "eo", "es", "es-AR", "es-MX", "es_419", "es_DO", "et",
    "eu", "fa", "fi", "fil", "fo", "fr", "fr-CA", "ga", "gl", "gsw", "he", "he_IL", "hi", "hr",
    "ht", "hu", "hy", "id", "is", "it", "ja", "jbo", "ka", "kab", "kk", "km", "kn", "ko", "kw",
    "ky", "lb", "lt-LT", "lv", "lzh", "mi", "mk", "ml", "mn", "mr", "ms", "mt", "my", "nb", "ne",
    "nl", "nn", "oc", "or", "pa", "pl", "pr", "pt", "pt-BR", "pt-PT", "ro", "ru", "si", "sk",
    "sl-SI", "sn", "sq", "sr", "sv", "sw", "ta", "te", "th", "tr", "ug", "uk", "ur", "ur_PK", "uz",
    "vi", "zh-CN", "zh-HK", "zh-TW", "zu",
];

fn localization_options() -> Vec<LocalizationOptionResponse> {
    let display_names = culture_display_names_by_tag();
    let mut options = JELLYFIN_LOCALIZATION_OPTION_VALUES
        .iter()
        .map(|value| LocalizationOptionResponse {
            name: localization_option_name(&display_names, value),
            value: (*value).to_string(),
        })
        .collect::<Vec<_>>();
    options.sort_by(|left, right| left.name.to_lowercase().cmp(&right.name.to_lowercase()));
    options
}

pub(crate) fn countries() -> Vec<CountryInfoResponse> {
    [
        ("AF", "Afghanistan", "AF", "AFG"),
        ("AL", "Albania", "AL", "ALB"),
        ("DZ", "Algeria", "DZ", "DZA"),
        ("AR", "Argentina", "AR", "ARG"),
        ("AM", "Armenia", "AM", "ARM"),
        ("AU", "Australia", "AU", "AUS"),
        ("AT", "Austria", "AT", "AUT"),
        ("AZ", "Azerbaijan", "AZ", "AZE"),
        ("BH", "Bahrain", "BH", "BHR"),
        ("BD", "Bangladesh", "BD", "BGD"),
        ("BY", "Belarus", "BY", "BLR"),
        ("BE", "Belgium", "BE", "BEL"),
        ("BZ", "Belize", "BZ", "BLZ"),
        ("VE", "Bolivarian Republic of Venezuela", "VE", "VEN"),
        ("BO", "Bolivia", "BO", "BOL"),
        ("BA", "Bosnia and Herzegovina", "BA", "BIH"),
        ("BW", "Botswana", "BW", "BWA"),
        ("BR", "Brazil", "BR", "BRA"),
        ("BN", "Brunei Darussalam", "BN", "BRN"),
        ("BG", "Bulgaria", "BG", "BGR"),
        ("KH", "Cambodia", "KH", "KHM"),
        ("CM", "Cameroon", "CM", "CMR"),
        ("CA", "Canada", "CA", "CAN"),
        ("029", "Caribbean", "029", "029"),
        ("CL", "Chile", "CL", "CHL"),
        ("CO", "Colombia", "CO", "COL"),
        ("CD", "Congo [DRC]", "CD", "COD"),
        ("CR", "Costa Rica", "CR", "CRI"),
        ("HR", "Croatia", "HR", "HRV"),
        ("CZ", "Czech Republic", "CZ", "CZE"),
        ("DK", "Denmark", "DK", "DNK"),
        ("DO", "Dominican Republic", "DO", "DOM"),
        ("EC", "Ecuador", "EC", "ECU"),
        ("EG", "Egypt", "EG", "EGY"),
        ("SV", "El Salvador", "SV", "SLV"),
        ("ER", "Eritrea", "ER", "ERI"),
        ("EE", "Estonia", "EE", "EST"),
        ("ET", "Ethiopia", "ET", "ETH"),
        ("FO", "Faroe Islands", "FO", "FRO"),
        ("FI", "Finland", "FI", "FIN"),
        ("FR", "France", "FR", "FRA"),
        ("GE", "Georgia", "GE", "GEO"),
        ("DE", "Germany", "DE", "DEU"),
        ("GR", "Greece", "GR", "GRC"),
        ("GL", "Greenland", "GL", "GRL"),
        ("GT", "Guatemala", "GT", "GTM"),
        ("HT", "Haiti", "HT", "HTI"),
        ("HN", "Honduras", "HN", "HND"),
        ("HK", "Hong Kong S.A.R.", "HK", "HKG"),
        ("HU", "Hungary", "HU", "HUN"),
        ("IS", "Iceland", "IS", "ISL"),
        ("IN", "India", "IN", "IND"),
        ("ID", "Indonesia", "ID", "IDN"),
        ("IR", "Iran", "IR", "IRN"),
        ("IQ", "Iraq", "IQ", "IRQ"),
        ("IE", "Ireland", "IE", "IRL"),
        ("PK", "Pakistan", "PK", "PAK"),
        ("IL", "Israel", "IL", "ISR"),
        ("IT", "Italy", "IT", "ITA"),
        ("CI", "Ivory Coast", "CI", "CIV"),
        ("JM", "Jamaica", "JM", "JAM"),
        ("JP", "Japan", "JP", "JPN"),
        ("JO", "Jordan", "JO", "JOR"),
        ("KZ", "Kazakhstan", "KZ", "KAZ"),
        ("KE", "Kenya", "KE", "KEN"),
        ("KR", "Korea", "KR", "KOR"),
        ("KW", "Kuwait", "KW", "KWT"),
        ("KG", "Kyrgyzstan", "KG", "KGZ"),
        ("LA", "Lao P.D.R.", "LA", "LAO"),
        ("419", "Latin America", "419", "419"),
        ("LV", "Latvia", "LV", "LVA"),
        ("LB", "Lebanon", "LB", "LBN"),
        ("LY", "Libya", "LY", "LBY"),
        ("LI", "Liechtenstein", "LI", "LIE"),
        ("LT", "Lithuania", "LT", "LTU"),
        ("LU", "Luxembourg", "LU", "LUX"),
        ("MO", "Macao S.A.R.", "MO", "MAC"),
        ("MK", "Macedonia (FYROM)", "MK", "MKD"),
        ("MY", "Malaysia", "MY", "MYS"),
        ("MV", "Maldives", "MV", "MDV"),
        ("ML", "Mali", "ML", "MLI"),
        ("MT", "Malta", "MT", "MLT"),
        ("MX", "Mexico", "MX", "MEX"),
        ("MN", "Mongolia", "MN", "MNG"),
        ("ME", "Montenegro", "ME", "MNE"),
        ("MA", "Morocco", "MA", "MAR"),
        ("NP", "Nepal", "NP", "NPL"),
        ("NL", "Netherlands", "NL", "NLD"),
        ("NZ", "New Zealand", "NZ", "NZL"),
        ("NI", "Nicaragua", "NI", "NIC"),
        ("NG", "Nigeria", "NG", "NGA"),
        ("NO", "Norway", "NO", "NOR"),
        ("OM", "Oman", "OM", "OMN"),
        ("PS", "Palestine", "PS", "PSE"),
        ("PA", "Panama", "PA", "PAN"),
        ("PY", "Paraguay", "PY", "PRY"),
        ("CN", "People's Republic of China", "CN", "CHN"),
        ("PE", "Peru", "PE", "PER"),
        ("PH", "Philippines", "PH", "PHL"),
        ("PL", "Poland", "PL", "POL"),
        ("PT", "Portugal", "PT", "PRT"),
        ("MC", "Principality of Monaco", "MC", "MCO"),
        ("PR", "Puerto Rico", "PR", "PRI"),
        ("QA", "Qatar", "QA", "QAT"),
        ("MD", "Republica Moldova", "MD", "MDA"),
        ("RE", "Réunion", "RE", "REU"),
        ("RO", "Romania", "RO", "ROU"),
        ("RU", "Russia", "RU", "RUS"),
        ("RW", "Rwanda", "RW", "RWA"),
        ("SA", "Saudi Arabia", "SA", "SAU"),
        ("SN", "Senegal", "SN", "SEN"),
        ("RS", "Serbia", "RS", "SRB"),
        ("CS", "Serbia and Montenegro (Former)", "CS", "SCG"),
        ("SG", "Singapore", "SG", "SGP"),
        ("SK", "Slovakia", "SK", "SVK"),
        ("SI", "Slovenia", "SI", "SVN"),
        ("SO", "Somalia", "SO", "SOM"),
        ("ZA", "South Africa", "ZA", "ZAF"),
        ("ES", "Spain", "ES", "ESP"),
        ("LK", "Sri Lanka", "LK", "LKA"),
        ("SE", "Sweden", "SE", "SWE"),
        ("CH", "Switzerland", "CH", "CHE"),
        ("SY", "Syria", "SY", "SYR"),
        ("TW", "Taiwan", "TW", "TWN"),
        ("TJ", "Tajikistan", "TJ", "TAJ"),
        ("TZ", "Tanzania", "TZ", "TZA"),
        ("TH", "Thailand", "TH", "THA"),
        ("TT", "Trinidad and Tobago", "TT", "TTO"),
        ("TN", "Tunisia", "TN", "TUN"),
        ("TR", "Turkey", "TR", "TUR"),
        ("TM", "Turkmenistan", "TM", "TKM"),
        ("AE", "U.A.E.", "AE", "ARE"),
        ("UA", "Ukraine", "UA", "UKR"),
        ("GB", "United Kingdom", "GB", "GBR"),
        ("US", "United States", "US", "USA"),
        ("UY", "Uruguay", "UY", "URY"),
        ("UZ", "Uzbekistan", "UZ", "UZB"),
        ("VN", "Vietnam", "VN", "VNM"),
        ("YE", "Yemen", "YE", "YEM"),
        ("ZW", "Zimbabwe", "ZW", "ZWE"),
    ]
    .into_iter()
    .map(country_info)
    .collect()
}

fn country_info(
    (name, display_name, two_letter_iso_region_name, three_letter_iso_region_name): (
        &'static str,
        &'static str,
        &'static str,
        &'static str,
    ),
) -> CountryInfoResponse {
    CountryInfoResponse {
        name,
        display_name,
        two_letter_iso_region_name,
        three_letter_iso_region_name,
    }
}

pub(crate) fn cultures() -> Vec<CultureResponse> {
    let mut seen_display_names = HashSet::new();
    let mut cultures = include_str!("localization_compat/iso6392.txt")
        .lines()
        .filter_map(culture_from_iso6392_line)
        .filter(|culture| seen_display_names.insert(culture.display_name.to_lowercase()))
        .collect::<Vec<_>>();
    cultures.sort_by(|left, right| left.display_name.cmp(&right.display_name));
    cultures
}

fn culture_from_iso6392_line(line: &str) -> Option<CultureResponse> {
    if line.trim().is_empty() {
        return None;
    }

    let parts = line.split('|').collect::<Vec<_>>();
    assert_eq!(parts.len(), 5, "invalid culture data found at: '{line}'");

    let display_name = parts[3];
    if display_name.trim().is_empty() {
        return None;
    }

    let two_letter_iso_language_name = if parts[2].trim().is_empty() {
        ""
    } else {
        parts[2]
    };
    let name = if two_letter_iso_language_name.contains('-') {
        two_letter_iso_language_name
    } else {
        display_name
    };
    let mut three_letter_iso_language_names = vec![parts[0].to_string()];
    if !parts[1].trim().is_empty() {
        three_letter_iso_language_names.push(parts[1].to_string());
    }

    Some(CultureResponse {
        name: name.to_string(),
        display_name: display_name.to_string(),
        two_letter_iso_language_name: two_letter_iso_language_name.to_string(),
        three_letter_iso_language_name: three_letter_iso_language_names.first().cloned(),
        three_letter_iso_language_names,
    })
}

fn culture_display_names_by_tag() -> HashMap<String, String> {
    let mut display_names = HashMap::new();
    for culture in cultures() {
        if !culture.two_letter_iso_language_name.is_empty() {
            display_names
                .entry(culture.two_letter_iso_language_name.to_ascii_lowercase())
                .or_insert_with(|| culture.display_name.clone());
        }
        display_names
            .entry(culture.name.to_ascii_lowercase())
            .or_insert(culture.display_name);
    }
    display_names
}

fn localization_option_name(display_names: &HashMap<String, String>, value: &str) -> String {
    let normalized_value = value.replace('_', "-");
    let lookup_key = normalized_value.to_ascii_lowercase();
    if let Some(name) = display_names.get(&lookup_key) {
        return name.clone();
    }

    normalized_value
        .split_once('-')
        .and_then(|(language, _region)| display_names.get(language))
        .cloned()
        .unwrap_or_else(|| value.to_string())
}

pub(crate) fn parental_ratings() -> Vec<ParentalRatingResponse> {
    [
        ("Unrated", None),
        ("Approved", Some((0, Some(0)))),
        ("G", Some((0, Some(0)))),
        ("TV-G", Some((0, Some(0)))),
        ("TV-Y", Some((0, Some(0)))),
        ("TV-Y7", Some((7, Some(0)))),
        ("TV-Y7-FV", Some((7, Some(1)))),
        ("PG", Some((10, Some(0)))),
        ("TV-PG", Some((10, Some(0)))),
        ("TV-PG-D", Some((10, Some(1)))),
        ("TV-PG-L", Some((10, Some(1)))),
        ("TV-PG-S", Some((10, Some(1)))),
        ("TV-PG-V", Some((10, Some(1)))),
        ("TV-PG-DL", Some((10, Some(1)))),
        ("TV-PG-DS", Some((10, Some(1)))),
        ("TV-PG-DV", Some((10, Some(1)))),
        ("TV-PG-LS", Some((10, Some(1)))),
        ("TV-PG-LV", Some((10, Some(1)))),
        ("TV-PG-SV", Some((10, Some(1)))),
        ("TV-PG-DLS", Some((10, Some(1)))),
        ("TV-PG-DLV", Some((10, Some(1)))),
        ("TV-PG-DSV", Some((10, Some(1)))),
        ("TV-PG-LSV", Some((10, Some(1)))),
        ("TV-PG-DLSV", Some((10, Some(1)))),
        ("PG-13", Some((13, Some(0)))),
        ("TV-14", Some((14, Some(0)))),
        ("TV-14-D", Some((14, Some(1)))),
        ("TV-14-L", Some((14, Some(1)))),
        ("TV-14-S", Some((14, Some(1)))),
        ("TV-14-V", Some((14, Some(1)))),
        ("TV-14-DL", Some((14, Some(1)))),
        ("TV-14-DS", Some((14, Some(1)))),
        ("TV-14-DV", Some((14, Some(1)))),
        ("TV-14-LS", Some((14, Some(1)))),
        ("TV-14-LV", Some((14, Some(1)))),
        ("TV-14-SV", Some((14, Some(1)))),
        ("TV-14-DLS", Some((14, Some(1)))),
        ("TV-14-DLV", Some((14, Some(1)))),
        ("TV-14-DSV", Some((14, Some(1)))),
        ("TV-14-LSV", Some((14, Some(1)))),
        ("TV-14-DLSV", Some((14, Some(1)))),
        ("R", Some((17, Some(0)))),
        ("NC-17", Some((17, Some(1)))),
        ("TV-MA", Some((17, Some(1)))),
        ("TV-MA-L", Some((17, Some(1)))),
        ("TV-MA-S", Some((17, Some(1)))),
        ("TV-MA-V", Some((17, Some(1)))),
        ("TV-MA-LS", Some((17, Some(1)))),
        ("TV-MA-LV", Some((17, Some(1)))),
        ("TV-MA-SV", Some((17, Some(1)))),
        ("TV-MA-LSV", Some((17, Some(1)))),
        ("TV-X", Some((18, Some(0)))),
        ("TV-AO", Some((18, Some(0)))),
        ("21", Some((21, None))),
        ("XXX", Some((1000, None))),
        ("Banned", Some((1001, None))),
    ]
    .into_iter()
    .map(|(name, rating_score)| parental_rating_response(name, rating_score))
    .collect()
}

fn parental_rating_response(
    name: &'static str,
    rating_score: Option<(i32, Option<i32>)>,
) -> ParentalRatingResponse {
    match rating_score {
        Some((score, sub_score)) => ParentalRatingResponse {
            name,
            value: Some(score),
            rating_score: Some(ParentalRatingScoreResponse { score, sub_score }),
        },
        None => ParentalRatingResponse {
            name,
            value: None,
            rating_score: None,
        },
    }
}

fn first_setup_or_authenticated_actor(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
) -> std::result::Result<ActorContext, Response> {
    match state.app.owner_bootstrap_allowed() {
        // First-run setup is only open to the operator on the server itself.
        Ok(true) if !is_remote_request(peer_addr) => return Ok(state.app.system_actor()),
        Ok(true) => return Err(StatusCode::FORBIDDEN.into_response()),
        Ok(false) => {}
        Err(error) => {
            warn!(%error, "failed to resolve first-time setup state for localization routes");
            return Err(StatusCode::INTERNAL_SERVER_ERROR.into_response());
        }
    }

    let request_is_remote = is_away_from_home(peer_addr);
    let actor = request_actor(&state.app, headers, request_is_remote)?;
    if !actor.is_authenticated() && !actor.is_system {
        return Err(StatusCode::UNAUTHORIZED.into_response());
    }
    Ok(actor)
}
