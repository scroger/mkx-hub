use super::*;
use mkx_archive::statistics::{History, Trend};
use mkx_ipc::profile::{Metric, Trend as Panel};

pub(super) type Range = (u8, String, String);

pub(super) fn build(
    history: &History,
    (preset, from, until): &Range,
    players: Option<&mkx_archive::search::PlayerList>,
) -> (Panel, Option<Arc<Trend>>) {
    let mut panel = Panel {
        preset: *preset,
        from: from.clone(),
        until: until.clone(),
        ..Default::default()
    };
    let Some(period) = Trend::period(*preset, from, until, mkx_archive::search::today()) else {
        panel.note = tr!(
            "Введите обе даты в формате ДД.ММ.ГГГГ. Начало должно быть не позже конца.",
            "Use DD.MM.YYYY for both dates. The start must not be later than the end."
        )
        .into();
        return (panel, None);
    };
    let mut t = Trend::new(history, period);
    roster::prepare_opponents(&mut t, players);
    panel.sets = set_metrics(t.sets);
    let r = t.results;
    let played = r.played();
    let timed = played - t.missing_time;
    let sec = t.frames / 60;
    let time = if timed == 0 {
        "—".into()
    } else {
        format!("{}:{:02}:{:02}", sec / 3600, sec / 60 % 60, sec % 60)
    };
    let rate = score(Some(r));
    let caption = rate.short_rate_caption(mkx_locale::english());
    let items = [
        (tr!("Матчи", "Matches"), played, played.to_string()),
        (tr!("Победы", "Wins"), r.wins, r.wins.to_string()),
        (tr!("Поражения", "Losses"), r.losses, r.losses.to_string()),
        (
            caption.as_deref().unwrap_or(tr!("% побед", "Win rate")),
            r.decided(),
            rate.rate,
        ),
        (
            tr!("Серия побед", "Win streak"),
            t.current,
            t.current.to_string(),
        ),
        (
            tr!("Лучшая серия", "Best streak"),
            t.best,
            t.best.to_string(),
        ),
        (
            if timed > 0 && timed < played {
                tr!("В боях (часть)", "Partial time")
            } else {
                tr!("В боях", "Fight time")
            },
            timed,
            time,
        ),
        (tr!("Ничьи", "Draws"), r.draws, r.draws.to_string()),
        (
            tr!("Прерваны", "Interrupted"),
            r.interrupted,
            r.interrupted.to_string(),
        ),
        (
            tr!("Без итога", "Unknown"),
            r.unknown,
            r.unknown.to_string(),
        ),
    ];
    panel.totals = items
        .into_iter()
        .enumerate()
        .map(|(i, (title, n, value))| {
            let meaning = match i {
                3 => tr!("Матчи с победителем", "Decided matches"),
                6 => tr!(
                    "Матчи с известной длительностью",
                    "Matches with known duration"
                ),
                _ => title,
            };
            Metric {
                title: title.into(),
                value,
                hint: if i == 6 && timed < played {
                    format!("{meaning}  ·  {timed} / {played}")
                } else {
                    format!("{meaning}  ·  {n}")
                },
                enabled: n != 0,
                height: 0,
            }
        })
        .collect();
    if played == 0 {
        panel.note = if *preset == 0 {
            tr!(
                "Сыграйте онлайн с открытым лаунчером. Сохранять повтор необязательно.",
                "Play online with the launcher open. You don’t need to save the replay."
            )
        } else {
            tr!(
                "За этот период матчей нет. Выберите другой период.",
                "No matches in this period. Try a different period."
            )
        }
        .into()
    } else if t.intervals.is_empty() {
        panel.note = tr!(
            "У матчей нет дат для графика.",
            "These matches have no dates to plot."
        )
        .into();
    }
    let peak = t
        .intervals
        .iter()
        .map(|i| i.results.played())
        .max()
        .unwrap_or(1)
        .max(1);
    panel.points = t
        .intervals
        .iter()
        .map(|i| {
            let r = i.results;
            let a = i.first.strftime("%d.%m.%Y").to_string();
            let dates = if i.first == i.last {
                a
            } else {
                format!("{} – {}", a, i.last.strftime("%d.%m.%Y"))
            };
            let title = i.first.strftime("%d.%m").to_string();
            let played = r.played();
            let count = Metric {
                title: title.clone(),
                value: played.to_string(),
                hint: format!("{dates}   ·   {}  {played}", tr!("Матчи", "Matches")),
                enabled: played > 0,
                height: ((played as u64 * 1000) / peak as u64) as u16,
            };
            let value = score(Some(r)).rate;
            let rate = Metric {
                title,
                hint: format!(
                    "{dates}   ·   {value}   ·   {}  {}   /   {}  {}",
                    tr!("Победы", "Wins"),
                    r.wins,
                    tr!("Поражения", "Losses"),
                    r.losses
                ),
                value,
                enabled: r.decided() > 0,
                height: r.win_rate().unwrap_or(0),
            };
            [count, rate]
        })
        .collect();
    (panel, Some(Arc::new(t)))
}

pub(in crate::app) fn set_metrics(sets: Record) -> Vec<Metric> {
    let rate = score(Some(sets));
    let caption = rate.short_rate_caption(mkx_locale::english());
    [
        (tr!("Сеты", "Sets"), sets.played().to_string()),
        (tr!("Победы", "Wins"), sets.wins.to_string()),
        (tr!("Поражения", "Losses"), sets.losses.to_string()),
        (
            caption.as_deref().unwrap_or(tr!("% побед", "Win rate")),
            rate.rate,
        ),
        (tr!("Ничьи", "Draws"), sets.draws.to_string()),
        (tr!("Без итога", "Unknown"), sets.unknown.to_string()),
    ]
    .into_iter()
    .map(|(title, value)| Metric {
        title: title.into(),
        value,
        enabled: sets.played() > 0,
        hint: tr!("Сеты за выбранный период", "Sets in selected period").into(),
        ..Default::default()
    })
    .collect()
}
