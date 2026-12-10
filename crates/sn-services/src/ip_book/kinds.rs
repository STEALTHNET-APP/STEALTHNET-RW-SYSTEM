use sn_modules::NetworkKind;

const CDN: &[u32] = &[
    714, 6185, 12222, 13335, 14789, 16625, 19551, 20940, 21030, 21342, 28709, 30081, 32787, 33905,
    34164, 34879, 35994, 42240, 43048, 44239, 47542, 51464, 54113, 57363, 57724, 59796, 60922,
    64432, 132892, 197068, 199524, 200325, 200449, 201512, 201706, 202422, 202468, 202623, 203898,
    204720, 208006, 209242, 210756, 394536, 395747,
];

const HOSTING: &[u32] = &[
    6939, 7979, 8075, 8100, 8560, 8849, 9009, 9123, 12876, 13238, 14061, 14618, 15169, 16276,
    16509, 19527, 20473, 21100, 22612, 24774, 24940, 26496, 28753, 29182, 29802, 30633, 31898,
    34665, 35295, 35415, 35540, 36352, 37963, 39351, 39494, 39561, 40021, 40676, 41722, 42399,
    42831, 43350, 43489, 44112, 44731, 45090, 45102, 46664, 47583, 47764, 48219, 48282, 48287,
    48807, 49352, 49505, 49981, 50340, 50867, 51167, 51659, 51789, 53667, 55990, 56630, 56971,
    57043, 57973, 58061, 60062, 60068, 60117, 60781, 61976, 62010, 62240, 62282, 62904, 63023,
    63473, 63949, 132203, 136907, 141039, 197695, 197911, 198610, 198953, 200350, 200725, 201848,
    202023, 202425, 202448, 202984, 203493, 204428, 204601, 204665, 204916, 206092, 206873, 207713,
    208677, 209847, 210644, 210656, 212238, 213230, 215540, 216071, 216246, 395839, 396982, 400992,
];

const MOBILE: &[u32] = &[
    12958, 13155, 15378, 16345, 21497, 25159, 28884, 29190, 30922, 31133, 31163, 31195, 31205,
    31208, 31213, 31224, 35298, 39811, 42437, 47395, 48092, 48190, 50257, 64466,
];

const WORLDWIDE: &[u32] = &[
    174, 701, 702, 1273, 1299, 2914, 3257, 3356, 3491, 3549, 4637, 5511, 6453, 6461, 6762, 6830,
    8220, 8928, 9002, 12956, 13237, 14593, 37100, 58453,
];

const CDN_WORDS: &[&str] = &[
    "cdn",
    "content delivery",
    "ddos-guard",
    "anti-ddos",
    "antiddos",
];

const HOSTING_WORDS: &[&str] = &[
    "host",
    "vps",
    "vds",
    "server",
    "cloud",
    "datacent",
    "data cent",
    "data-cent",
    "data centr",
    "data-centr",
    "colocation",
    "dedicated",
    "dedic-",
    "vpn",
    "proxy",
    "selectel",
    "timeweb",
    "hetzner",
    "digitalocean",
    "leaseweb",
    "ovh ",
    "contabo",
    "scaleway",
    "datacamp",
    "m247",
    "melbikomas",
    "stark industries",
    "the constant company",
    "amazon",
    "oracle corporation",
    "alibaba",
    "tencent",
];

const MOBILE_WORDS: &[&str] = &[
    "mts pjsc",
    "mts ojsc",
    "megafon",
    "vimpelcom",
    "t2 mobile",
    "ekaterinburg-2000",
    "k-telekom",
    "ktk telecom",
    "miranda-media",
    "t-mob llc",
    "sberbank-telecom",
    "vtc-mobile",
    "aquafon",
    "tattelecom",
    "kyivstar",
    "vf ukraine",
    "lifecell",
    "lycamobile",
    "mobile telesystems",
    "\"best\" cjsc",
    "unitary enterprise a1",
    "kar-tel",
    "kcell",
    "mobile telecom-service",
    "unitel",
    "coscom",
    "universal mobile systems",
    "uzmobile",
    "nur telecom",
    "alfa telecom",
    "indigo tajikistan",
    "babilon-mobile",
    "altyn asyr",
    "viva armenia",
    "ucom cjsc",
    "magticom",
    "silknet",
    "azercell",
    "azerfon",
    "bakcell",
    "moldcell",
    "orange",
    "vodafone",
    "turkcell",
    "irancell",
    "rightel",
    "telenor",
    "telia",
    "tele2",
    "elisa oyj",
    "swisscom",
    "sunrise gmbh",
    "bouygues",
    "societe francaise du radiotelephone",
    "free mobile",
    "wind tre",
    "iliad",
    "polkomtel",
    "p4 sp",
    "hutchison",
    "telefonica",
    "etisalat",
    "ooredoo",
    "zain ",
    "bharti airtel",
    "reliance jio",
    "verizon wireless",
    "cellco",
    "at&t",
    "spacex",
    "starlink",
    "cellular",
    "wireless telecom",
    "gsm",
    "mobil ",
];

const BRANDS: &[(&str, &str)] = &[
    ("mts pjsc", "МТС"),
    ("mts ojsc", "МТС"),
    ("pjsc megafon", "МегаФон"),
    ("vimpelcom", "Билайн"),
    ("t2 mobile", "T2"),
    ("pjsc rostelecom", "Ростелеком"),
    ("er-telecom holding", "Дом.ру"),
    ("joint stock company transtelecom", "ТТК"),
    ("ttk-svyaz", "ТТК"),
    ("moscow city telephone", "МГТС"),
    ("t-mob llc", "Т-Мобайл"),
    ("sberbank-telecom", "СберМобайл"),
    ("ekaterinburg-2000", "Мотив"),
    ("tattelecom", "Таттелеком"),
    ("miranda-media", "Миранда-медиа"),
    ("ufanet", "Уфанет"),
    ("kyivstar", "Киевстар"),
    ("vf ukraine", "Vodafone Украина"),
    ("lifecell", "lifecell"),
    ("ukrtelecom", "Укртелеком"),
    ("beltelecom", "Белтелеком"),
    ("unitary enterprise a1", "A1 Беларусь"),
    ("mobile telesystems jllc", "МТС Беларусь"),
    ("\"best\" cjsc", "life:) Беларусь"),
    ("kazakhtelecom", "Казахтелеком"),
    ("kar-tel", "Beeline Казахстан"),
    ("kcell", "Kcell"),
    ("mobile telecom-service", "Tele2 Казахстан"),
    ("uzbektelekom", "Узбектелеком"),
    ("unitel llc", "Beeline Узбекистан"),
    ("coscom", "Ucell"),
    ("universal mobile systems", "Mobiuz"),
    ("sky mobile", "Beeline Кыргызстан"),
    ("nur telecom", "О! Кыргызстан"),
];

const FORMS: &[&str] = &[
    "PJSC", "JSC", "OJSC", "CJSC", "LLC", "OOO", "ZAO", "OAO", "PAO", "AO", "IP", "LTD", "LTD.",
    "TOO", "PE", "FOP", "TOV", "PP", "SA", "S.A.", "SAS", "AB", "UAB", "GMBH", "BV", "B.V.", "THE",
    "PRJSC", "TOB", "JV", "JC", "FGUP", "OY", "AS", "A/S",
];

fn named(text: &str, words: &[&str]) -> bool {
    words.iter().any(|word| text.contains(word))
}

fn mobile_word(text: &str) -> bool {
    text.match_indices("mobile").any(|(at, _)| {
        let head = &text[..at];
        let tail = &text[at + "mobile".len()..];
        !head.ends_with("auto") && !tail.starts_with("ye") && !tail.starts_with("card")
    })
}

pub fn kind(asn: u32, name: &str) -> NetworkKind {
    if CDN.contains(&asn) {
        return NetworkKind::Cdn;
    }
    if HOSTING.contains(&asn) {
        return NetworkKind::Hosting;
    }
    if MOBILE.contains(&asn) {
        return NetworkKind::Mobile;
    }
    let text = name.to_lowercase();
    if named(&text, CDN_WORDS) {
        NetworkKind::Cdn
    } else if named(&text, HOSTING_WORDS) {
        NetworkKind::Hosting
    } else if named(&text, MOBILE_WORDS) || mobile_word(&text) {
        NetworkKind::Mobile
    } else {
        NetworkKind::Home
    }
}

pub fn worldwide(asn: u32) -> bool {
    WORLDWIDE.contains(&asn)
}

fn handle(word: &str) -> bool {
    if FORMS.contains(&word.to_uppercase().as_str()) {
        return false;
    }
    let letters = word.chars().any(char::is_alphabetic);
    letters
        && (word.contains(['-', '_'])
            || !word.chars().any(char::is_lowercase)
            || word.chars().any(|c| c.is_ascii_digit()))
}

fn organisation(raw: &str) -> &str {
    let raw = raw.trim();
    if let Some((_, rest)) = raw.split_once(" - ")
        && !rest.trim().is_empty()
    {
        return rest.trim();
    }
    match raw.split_once(' ') {
        Some((head, rest))
            if handle(head) && rest.chars().filter(|c| c.is_alphabetic()).count() >= 3 =>
        {
            rest.trim()
        }
        _ => raw,
    }
}

pub fn title(raw: &str) -> String {
    let text = raw.to_lowercase();
    if let Some((_, brand)) = BRANDS.iter().find(|(word, _)| text.contains(word)) {
        return (*brand).to_string();
    }
    organisation(raw).chars().take(80).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn вид_сети_узнаётся_по_номеру_и_названию() {
        for (asn, name, expected) in [
            (13335, "CLOUDFLARENET - Cloudflare, Inc.", NetworkKind::Cdn),
            (57724, "DDOS-GUARD DDOS-GUARD LTD", NetworkKind::Cdn),
            (
                24940,
                "HETZNER-AS Hetzner Online GmbH",
                NetworkKind::Hosting,
            ),
            (49505, "SELECTEL JSC Selectel", NetworkKind::Hosting),
            (8263, "Cloud-Megafon PJSC MegaFon", NetworkKind::Hosting),
            (60490, "MTS-CLOUD MTS PJSC", NetworkKind::Hosting),
            (44731, "MWS MTS PJSC", NetworkKind::Hosting),
            (31133, "MF-MGSM-AS PJSC MegaFon", NetworkKind::Mobile),
            (8359, "MTS MTS PJSC", NetworkKind::Mobile),
            (3216, "SOVAM-AS PJSC \"Vimpelcom\"", NetworkKind::Mobile),
            (12958, "MCC T2 Mobile LLC", NetworkKind::Mobile),
            (15895, "KSNET-AS \"Kyivstar\" PJSC", NetworkKind::Mobile),
            (21497, "UMC-AS PrJSC \"VF UKRAINE\"", NetworkKind::Mobile),
            (12389, "ROSTELECOM-AS PJSC Rostelecom", NetworkKind::Home),
            (
                9049,
                "ERTH-TRANSIT-AS JSC \"ER-Telecom Holding\"",
                NetworkKind::Home,
            ),
            (
                6697,
                "BELPAK-AS Republican Unitary Telecommunication Enterprise Beltelecom",
                NetworkKind::Home,
            ),
            (
                31061,
                "UKRAVTO-AS LLC \"Ukrainian Automobile Corporation\"",
                NetworkKind::Home,
            ),
            (
                1,
                "Mobileye-AS Mobileye Vision Technologies Ltd",
                NetworkKind::Home,
            ),
            (1, "", NetworkKind::Home),
        ] {
            assert_eq!(kind(asn, name), expected, "{asn} {name}");
        }
    }

    #[test]
    fn название_сети_читается_без_технического_имени() {
        for (raw, expected) in [
            ("MTS MTS PJSC", "МТС"),
            ("BEE-AS PJSC \"Vimpelcom\"", "Билайн"),
            ("PJSC Rostelecom", "Ростелеком"),
            ("ERTH-TRANSIT-AS JSC \"ER-Telecom Holding\"", "Дом.ру"),
            ("CLOUDFLARENET - Cloudflare, Inc.", "Cloudflare, Inc."),
            ("HETZNER-AS Hetzner Online GmbH", "Hetzner Online GmbH"),
            ("SELECTEL JSC Selectel", "JSC Selectel"),
            ("BN-AS Business Network Ltd", "Business Network Ltd"),
            ("AS8773 Some Net", "Some Net"),
            ("TATINT-AS OY", "TATINT-AS OY"),
            ("Business Network Ltd", "Business Network Ltd"),
            ("OOO WestCall Ltd.", "OOO WestCall Ltd."),
            ("ROSTELEKOM", "ROSTELEKOM"),
            ("", ""),
        ] {
            assert_eq!(title(raw), expected, "{raw}");
        }
    }

    #[test]
    fn списки_номеров_не_пересекаются() {
        let mut all: Vec<u32> = [CDN, HOSTING, MOBILE].concat();
        let count = all.len();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), count);
    }
}
