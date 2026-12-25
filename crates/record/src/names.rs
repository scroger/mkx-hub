//! Labels indexed by script identity. Trait numbers do not follow menu order.
use crate::RecInfo;

/// Presentation only. Preserve the script identifier in recordings and the index.
pub fn arena(script: &str, english: bool) -> &str {
    const STAGES: &[(&str, &str, &str)] = &[
        ("AztecCourtyard", "Двор императора", "Emperor's Courtyard"),
        ("Cove", "Бухта", "The Kove"),
        ("Crossroads", "Перекрёсток", "Krossroads"),
        ("DestroyedCity", "Разрушенный город", "Destroyed City"),
        (
            "DestroyedCityPast",
            "Город в прошлом",
            "Destroyed City (Past)",
        ),
        ("JinseiChamber", "Зал Цзиньсей", "Jinsei Chamber"),
        ("JinseiChamberRed", "Зал Цзиньсей", "Jinsei Chamber"),
        ("Jungle", "Джунгли Куатан", "Kuatan Jungle"),
        ("LinKueiTemple", "Храм Лин Куэй", "Lin Kuei Temple"),
        (
            "OWMarketplace",
            "Рынок Внешнего мира",
            "Outworld Marketplace",
        ),
        ("Pit", "Яма", "The Pit"),
        ("QuanChiFortress", "Крепость Куан Чи", "Quan Chi's Fortress"),
        ("RefugeeCamp", "Лагерь беженцев", "Refugee Camp"),
        ("SkyTemple", "Небесный храм", "Sky Temple"),
        ("SkyTempleRed", "Небесный храм", "Sky Temple"),
        ("SnowForest", "Мёртвый лес", "Dead Woods"),
        ("SnowForestRed", "Мёртвый лес", "Dead Woods"),
        ("TrainingRoom", "Тренировочный зал", "Training Room"),
    ];
    let name = script.trim();
    STAGES
        .iter()
        .find(|(id, _, _)| id.eq_ignore_ascii_case(name))
        .map_or(name, |&(_, ru, en)| if english { en } else { ru })
}

#[test]
fn arena_names_follow_the_viewer_language() {
    assert_eq!(arena("trainingroom", false), "Тренировочный зал");
    assert_eq!(arena("TrainingRoom", true), "Training Room");
    assert_eq!(arena("Pit", false), "Яма");
    assert_eq!(arena("OWMarketplace", true), "Outworld Marketplace");
    assert_eq!(arena("CustomStage", false), "CustomStage");
}

#[derive(Debug)]
pub struct Fighter {
    pub script: &'static str,
    /// Slot zero names the fighter. Slots 1..=3 name the corresponding traits.
    pub en: [&'static str; 4],
    pub ru: [&'static str; 4],
}

pub const ROSTER: &[Fighter] = &[
    Fighter {
        script: "alien",
        en: ["Alien", "Acidic", "Konjurer", "Tarkatan"],
        ru: ["Чужой", "Кислотник", "Трюкач", "Таркатанец"],
    },
    Fighter {
        script: "aztec",
        en: ["Kotal Kahn", "Blood God", "War God", "Sun God"],
        ru: ["Коталь Кан", "Бог крови", "Бог войны", "Бог солнца"],
    },
    Fighter {
        script: "boraichodlc",
        en: ["Bo' Rai Cho", "Dragon Breath", "Drunken Master", "Bartitsu"],
        ru: ["Бо Рай Чо", "Дыхание дракона", "Пьяный мастер", "Бартицу"],
    },
    Fighter {
        script: "cagejr",
        en: ["Cassie Cage", "Hollywood", "Brawler", "Spec Ops"],
        ru: ["Кэсси Кейдж", "Голливуд", "Скандалист", "Спецоперация"],
    },
    Fighter {
        script: "ermac",
        en: ["Ermac", "Mystic", "Master of Souls", "Spectral"],
        ru: ["Ермак", "Мистик", "Повелитель душ", "Призрак"],
    },
    Fighter {
        script: "goro",
        en: ["Goro", "Kuatan Warrior", "Dragon Fangs", "Tigrar Fury"],
        ru: [
            "Горо",
            "Куатанский воин",
            "Клыки дракона",
            "Бешенство тигра",
        ],
    },
    Fighter {
        script: "jason",
        en: ["Jason", "Slasher", "Relentless", "Unstoppable"],
        ru: ["Джейсон", "Слэшер", "Беспощадный", "Неудержимый"],
    },
    Fighter {
        script: "jax",
        en: ["Jax", "Heavy Weapons", "Pumped Up", "Wrestler"],
        ru: ["Джакс", "Тяжёлое вооружение", "Подкачка", "Рестлер"],
    },
    Fighter {
        script: "jaxjr",
        en: ["Jacqui Briggs", "Shotgun", "Full Auto", "High Tech"],
        ru: ["Джеки Бриггс", "Дробовик", "Автомат", "Хай-Тек"],
    },
    Fighter {
        script: "johnnycage",
        en: ["Johnny Cage", "Fisticuffs", "Stunt Double", "A-List"],
        ru: ["Джонни Кейдж", "На кулачках", "Дублёр", "VIP"],
    },
    Fighter {
        script: "kano",
        en: ["Kano", "Cutthroat", "Cybernetic", "Commando"],
        ru: ["Кано", "Головорез", "Кибернетик", "Коммандо"],
    },
    Fighter {
        script: "kenshi",
        en: ["Kenshi", "Balanced", "Possessed", "Kenjutsu"],
        ru: ["Кенши", "Баланс", "Одержимый", "Кэндзюцу"],
    },
    Fighter {
        script: "kenshijr",
        en: ["Takeda", "Shirai Ryu", "Lasher", "Ronin"],
        ru: ["Такеда", "Сирай Рю", "Кнутобой", "Ронин"],
    },
    Fighter {
        script: "kitana",
        en: ["Kitana", "Royal Storm", "Assassin", "Mournful"],
        ru: ["Китана", "Королевский шторм", "Ассасин", "Скорбная"],
    },
    Fighter {
        script: "kunglao",
        en: ["Kung Lao", "Tempest", "Buzz Saw", "Hat Trick"],
        ru: ["Кун Лао", "Буря", "Бензопила", "Фокус со шляпой"],
    },
    Fighter {
        script: "kunglaojr",
        en: ["Kung Jin", "Ancestral", "Bojutsu", "Shaolin"],
        ru: ["Кун Цзинь", "Наследие", "Бодзюцу", "Шаолинь"],
    },
    Fighter {
        script: "ladybug",
        en: ["D'Vorah", "Brood Mother", "Swarm Queen", "Venomous"],
        ru: ["Ди'Вора", "Мать-героиня", "Пчелиная матка", "Отрава"],
    },
    Fighter {
        script: "leatherface",
        en: ["Leatherface", "Killer", "Butcher", "Pretty Lady"],
        ru: ["Кожаное лицо", "Убийца", "Мясник", "Красотка"],
    },
    Fighter {
        script: "liukang",
        en: ["Liu Kang", "Flame Fist", "Dragon's Fire", "Dualist"],
        ru: ["Лю Кан", "Огненный кулак", "Огонь дракона", "Дуализм"],
    },
    Fighter {
        script: "mastermale",
        en: ["Ferra/Torr", "Ruthless", "Vicious", "Lackey"],
        ru: ["Ферра и Торр", "Беспощадность", "Злоба", "Лакей"],
    },
    Fighter {
        script: "mileena",
        en: ["Mileena", "Piercing", "Ethereal", "Ravenous"],
        ru: ["Милина", "Пронизывающая", "Бесплотная", "Хищница"],
    },
    Fighter {
        script: "nomad",
        en: ["Erron Black", "Gunslinger", "Outlaw", "Marksman"],
        ru: ["Эррон Блэк", "Стрелок", "Преступник", "Снайпер"],
    },
    Fighter {
        script: "predator",
        en: ["Predator", "Warrior", "Hunter", "Hish-Qu-Ten"],
        ru: ["Хищник", "Воин", "Охотник", "Хиш-ку-тен"],
    },
    Fighter {
        script: "quanchi",
        en: ["Quan Chi", "Sorcerer", "Warlock", "Summoner"],
        ru: ["Куан Чи", "Чародей", "Чернокнижник", "Заклинатель"],
    },
    Fighter {
        script: "raiden",
        en: ["Raiden", "Thunder God", "Displacer", "Master of Storms"],
        ru: ["Райден", "Бог грома", "Вытеснитель", "Повелитель бурь"],
    },
    Fighter {
        script: "reptile",
        en: ["Reptile", "Deceptive", "Nimble", "Noxious"],
        ru: ["Рептилия", "Мнимый", "Ловкий", "Ядовитый"],
    },
    Fighter {
        script: "scorpion",
        en: ["Scorpion", "Ninjutsu", "Hellfire", "Inferno"],
        ru: ["Скорпион", "Ниндзюцу", "Адское пламя", "Инферно"],
    },
    Fighter {
        script: "shinnok",
        en: ["Shinnok", "Impostor", "Bone Shaper", "Necromancer"],
        ru: ["Шиннок", "Самозванец", "Игра в кости", "Некромант"],
    },
    Fighter {
        script: "sonya",
        en: ["Sonya Blade", "Covert Ops", "Demolition", "Special Forces"],
        ru: ["Соня Блейд", "Спецагент", "Уничтожение", "Спецназ"],
    },
    Fighter {
        script: "subzero",
        en: ["Sub-Zero", "Cryomancer", "Unbreakable", "Grandmaster"],
        ru: [
            "Саб-Зиро",
            "Криомансер",
            "Непробиваемость",
            "Великий мастер",
        ],
    },
    Fighter {
        script: "tanyadlc",
        en: ["Tanya", "Kobu Jutsu", "Dragon Naginata", "Pyromancer"],
        ru: ["Таня", "Кобу Дзюцу", "Драконья нагината", "Пиромант"],
    },
    Fighter {
        script: "tremor",
        en: ["Tremor", "Aftershock", "Metallic", "Crystalline"],
        ru: ["Тремор", "Афтершок", "Металлический", "Кристаллический"],
    },
    Fighter {
        script: "triborg",
        en: ["Triborg", "Sektor", "Cyrax", "Smoke"],
        ru: ["Триборг", "Сектор", "Сайрекс", "Смоук"],
    },
];

pub fn fighter_script(fighter: &str) -> &str {
    let code = fighter.rsplit_once('_').map_or(fighter, |(s, _)| s);
    match code {
        "tanya" => "tanyadlc",
        "boraicho" => "boraichodlc",
        _ => code,
    }
}

fn lookup(code: &str) -> Option<&'static Fighter> {
    ROSTER.iter().find(|f| f.script == fighter_script(code))
}

fn trait_number(code: &str, name: &str) -> Option<usize> {
    let (script, number) = name.split_at_checked(name.len().checked_sub(1)?)?;
    if fighter_script(script) != code {
        return None;
    }
    match number {
        "1" => Some(1),
        "2" => Some(2),
        "3" => Some(3),
        _ => None,
    }
}

pub fn fighter_name(fighter: &str) -> String {
    lookup(fighter).map_or_else(
        || {
            let mut c = fighter_script(fighter).chars();
            c.next()
                .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                .unwrap_or_default()
        },
        |f| f.en[0].to_owned(),
    )
}

pub fn variation_name(name: &str) -> Option<&'static str> {
    let f = lookup(name.get(..name.len().checked_sub(1)?)?)?;
    Some(f.en[trait_number(f.script, name)?])
}

/// A fighter can have no trait. A lone trait belongs to its matching fighter,
/// not necessarily the first slot. Never guess a side in an incomplete mirror.
pub fn side(info: &RecInfo, index: usize) -> Option<(&'static Fighter, usize)> {
    let f = lookup(info.fighters.get(index)?)?;
    let mirror = info
        .fighters
        .iter()
        .filter(|s| fighter_script(s) == f.script)
        .count()
        > 1;
    let mut traits = info
        .variations
        .iter()
        .filter_map(|s| trait_number(f.script, s));
    let n = if mirror {
        if info.variations.len() == 2 {
            trait_number(f.script, &info.variations[index]).unwrap_or_default()
        } else {
            0
        }
    } else {
        match (traits.next(), traits.next()) {
            (Some(n), None) => n,
            _ => 0,
        }
    };
    Some((f, n))
}

pub fn russian_label(info: &RecInfo, index: usize) -> String {
    label(info, index, false)
}

pub fn label(info: &RecInfo, index: usize, english: bool) -> String {
    match side(info, index) {
        Some((f, n)) => {
            let names = if english { &f.en } else { &f.ru };
            if n == 0 {
                names[0].into()
            } else {
                format!("{} · {}", names[0], names[n])
            }
        }
        None => info
            .fighters
            .get(index)
            .map(|name| fighter_name(name))
            .unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires MKX_GAME_DIR pointing to an installed game"]
    fn installed_traits() {
        use std::collections::BTreeSet;
        let root = std::path::PathBuf::from(std::env::var_os("MKX_GAME_DIR").unwrap());
        let installed: BTreeSet<_> = std::fs::read_dir(root.join("MKScript"))
            .unwrap()
            .map(|entry| {
                entry
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .to_ascii_lowercase()
            })
            .filter(|file| file.starts_with("trait_") && file.ends_with(".mko"))
            .collect();
        let expected: BTreeSet<_> = ROSTER
            .iter()
            .flat_map(|f| (1..=3).map(move |n| format!("trait_{}{n}.mko", f.script)))
            .collect();
        assert_eq!(installed, expected);
    }

    #[test]
    fn catalog() {
        assert_eq!(ROSTER.len(), 33);
        let mut scripts = std::collections::HashSet::new();
        for f in ROSTER {
            assert!(scripts.insert(f.script));
            assert!(f.en.iter().chain(&f.ru).all(|s| !s.is_empty()));
            for n in 1..=3 {
                assert_eq!(variation_name(&format!("{}{n}", f.script)), Some(f.en[n]));
            }
        }
        assert_eq!(fighter_name("newguy_a"), "Newguy");
        assert_eq!(fighter_name("tanya_a"), "Tanya");
        assert_eq!(variation_name("reptile2"), Some("Nimble"));
        assert_eq!(variation_name("reptile12"), None);
        assert_eq!(variation_name("tremor2"), Some("Metallic"));
        assert_eq!(variation_name("leatherface2"), Some("Butcher"));
        assert_eq!(variation_name("cagejr"), None);
    }

    #[test]
    fn missing_traits_and_mirrors() {
        let mut info = RecInfo {
            fighters: vec!["triborg_a".into(), "cagejr_o".into()],
            variations: vec!["cagejr3".into()],
            ..Default::default()
        };
        assert_eq!(label(&info, 1, true), "Cassie Cage · Spec Ops");
        assert_eq!(russian_label(&info, 0), "Триборг");
        assert_eq!(russian_label(&info, 1), "Кэсси Кейдж · Спецоперация");
        info.fighters[0] = "cagejr_a".into();
        assert_eq!(side(&info, 0).unwrap().1, 0);
        info.variations.push("cagejr1".into());
        assert_eq!(side(&info, 0).unwrap().1, 3);
        assert_eq!(side(&info, 1).unwrap().1, 1);
    }
}
