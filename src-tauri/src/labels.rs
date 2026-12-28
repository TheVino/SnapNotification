//! Strings drawn by the native side: tray and flyout.
use crate::settings::Lang;

const TABLE: &[(&str, &str, &str)] = &[
    ("caps_on", "Caps Lock ativado", "Caps Lock on"),
    ("caps_off", "Caps Lock desativado", "Caps Lock off"),
    ("num_on", "Num Lock ativado", "Num Lock on"),
    ("num_off", "Num Lock desativado", "Num Lock off"),
    ("media", "Mídia", "Media"),
    ("sample_title", "Nome da música", "Track title"),
    ("sample_artist", "Artista", "Artist"),
    ("system_sounds", "Sons do sistema", "System sounds"),
    ("no_apps", "Nenhum programa com som", "No program is using sound"),
    ("settings", "Configurações", "Settings"),
    ("pause", "Pausar", "Pause"),
    ("quit", "Sair", "Quit"),
];

pub fn label(lang: Lang, key: &str) -> &'static str {
    let found = TABLE.iter().find(|row| row.0 == key);
    found.map_or("", |&(_, pt, en)| if lang == Lang::Pt { pt } else { en })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_has_both_languages() {
        for (key, pt, en) in TABLE {
            assert!(!pt.is_empty() && !en.is_empty(), "{key}");
        }
        assert_eq!(label(Lang::Pt, "caps_on"), "Caps Lock ativado");
        assert_eq!(label(Lang::En, "caps_on"), "Caps Lock on");
        assert_eq!(label(Lang::En, "nope"), "");
    }
}
