//! Log time: the page, the Home summary and the first-time setup.

use super::*;

#[test]
fn logtime_view_renders_clean_cards_and_home_summary() {
    let home = std::env::temp_dir().join(format!(
        "sauron-logtime-ui-{}",
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths.clone(), Config::default(), Tab::LogTime));

    app.logtime.snap.today_secs = 4 * 3600 + 12 * 60;
    app.logtime.snap.week_secs = 18 * 3600 + 40 * 60;
    app.logtime.snap.month_secs = 72 * 3600 + 5 * 60;
    let _ = app.view();

    // Selecting Sunday (`6`) updates Config on disk and re-renders both Log time and Home cleanly.
    let _ = app.update(Msg::LogTimeSetWeekStart(6));
    assert_eq!(app.c.week_start, 6);
    assert_eq!(Config::load(&paths).unwrap().week_start, 6);
    let _ = app.view();

    let _ = app.update(Msg::Tab(Tab::Home));
    let _ = app.view();

    // The first visit owns the modal until setup finishes.
    let _ = app.update(Msg::Tab(Tab::LogTime));
    assert!(matches!(app.modal, Some(Modal::LogTimeSetup(_))));
    let _ = app.update(Msg::LogTimeSetupDone);
    assert!(app.modal.is_none());
    app.logtime.snap.trailing_7_days[1] = (3 * 3600, true);
    app.logtime.snap.timelines[1] = sauron::logtime::DayTimeline {
        active_secs: 3 * 3600,
        locked_secs: 20 * 60,
        gross_secs: 3 * 3600 + 20 * 60,
        first_start: Some(1_795_000_000),
        segments: vec![
            sauron::logtime::TimelineSegment {
                start: 1_795_000_000,
                end: 1_795_005_400,
                kind: sauron::logtime::SegmentKind::InUse,
            },
            sauron::logtime::TimelineSegment {
                start: 1_795_005_400,
                end: 1_795_006_600,
                kind: sauron::logtime::SegmentKind::Locked,
            },
        ],
        hosts: vec!["c1r6p2".into()],
    };
    let _ = app.update(Msg::LogTimeSelectDay(Some(1)));
    assert_eq!(app.logtime.selected_days_ago, Some(1));
    let _ = app.view();
    assert!(matches!(app.modal, Some(Modal::LogTimeDay)));
    let _ = app.update(Msg::LogTimeTimelineView(TimelineView::FullDay));
    assert_eq!(app.logtime.timeline_view, Some(TimelineView::FullDay));
    // Clicking the same day again closes its sheet.
    let _ = app.update(Msg::LogTimeSelectDay(Some(1)));
    assert_eq!(app.logtime.selected_days_ago, None);
    assert!(app.modal.is_none());
    for range in [
        types::LogRange::Previous,
        types::LogRange::Month,
        types::LogRange::Week,
    ] {
        let _ = app.update(Msg::LogTimeRange(range));
        assert_eq!(app.logtime.range, range);
        let _ = app.view();
    }
    let _ = app.update(Msg::LogTimeSelectDay(Some(13)));
    assert_eq!(app.logtime.selected_days_ago, Some(13));
    let _ = app.update(Msg::Close);
    let _ = app.update(Msg::LogTimeClock);
    assert!(matches!(app.modal, Some(Modal::LogTimeClock)));
    let _ = app.update(Msg::Close);
    let _ = app.update(Msg::LogTimeHistory {
        previous: false,
        index: 0,
    });
    let _ = app.update(Msg::LogTimeHistory {
        previous: true,
        index: 6,
    });
    assert!(matches!(
        app.modal,
        Some(Modal::LogTimeHistory {
            previous: true,
            index: 6
        })
    ));
    let _ = app.update(Msg::Close);
    assert!(app.backdrop.since.is_none() && app.backdrop.image.is_none());

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn logtime_first_time_setup_wizard_steps_and_persists() {
    let home = std::env::temp_dir().join(format!(
        "sauron-logtime-setup-{}",
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths.clone(), Config::default(), Tab::Home));
    app.focused = true;

    assert!(!app.c.logtime_setup_seen);
    assert!(app.modal.is_none());

    // First visit to Log time opens Step 1 of the animated setup wizard.
    let _ = app.update(Msg::Tab(Tab::LogTime));
    assert!(matches!(
        app.modal,
        Some(Modal::LogTimeSetup(LogTimeStep::HowItWorks))
    ));
    assert!(app.animating());
    let _ = app.view();

    // Step 1 -> Step 2 (Limitations) -> Step 3 (WeekStart).
    let _ = app.update(Msg::LogTimeStepNext);
    assert!(matches!(
        app.modal,
        Some(Modal::LogTimeSetup(LogTimeStep::Limitations))
    ));
    let _ = app.view();

    let _ = app.update(Msg::LogTimeStepNext);
    assert!(matches!(
        app.modal,
        Some(Modal::LogTimeSetup(LogTimeStep::WeekStart))
    ));
    let _ = app.update(Msg::LogTimeSetWeekStart(6));
    assert_eq!(app.c.week_start, 6);
    let _ = app.view();

    // Finishing marks logtime_setup_seen on disk and closes the wizard.
    let _ = app.update(Msg::LogTimeSetupDone);
    assert!(app.modal.is_none());
    assert!(app.c.logtime_setup_seen);
    let loaded = Config::load(&paths).unwrap();
    assert!(loaded.logtime_setup_seen);
    assert_eq!(loaded.week_start, 6);

    // Visiting Log time again does NOT reopen the first-time popup.
    let _ = app.update(Msg::Tab(Tab::Home));
    let _ = app.update(Msg::Tab(Tab::LogTime));
    assert!(app.modal.is_none());

    // Reopening manually ("How it works") still works anytime.
    let _ = app.update(Msg::LogTimeShowSetup);
    assert!(matches!(
        app.modal,
        Some(Modal::LogTimeSetup(LogTimeStep::HowItWorks))
    ));

    std::fs::remove_dir_all(home).unwrap();
}

/// Every text the window shows, in order.
struct Texts(Vec<String>);

impl iced::advanced::widget::Operation for Texts {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn iced::advanced::widget::Operation)) {
        operate(self);
    }

    fn text(&mut self, _: Option<&iced::advanced::widget::Id>, _: iced::Rectangle, text: &str) {
        self.0.push(text.to_owned());
    }
}

/// The texts of the window as it is drawn now, laid out by iced's
/// headless software renderer.
pub(super) fn window_texts(app: &App) -> Vec<String> {
    use iced::advanced::{layout::Limits, renderer::Headless, widget::Tree, Layout};
    let renderer = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(<iced::Renderer as Headless>::new(
            iced::Font::default(),
            iced::Pixels(16.),
            Some("tiny-skia"),
        ))
        .unwrap();
    let mut view = app.render();
    let mut tree = Tree::new(&view);
    let limits = Limits::new(iced::Size::ZERO, iced::Size::new(1000., 700.));
    let node = view.as_widget_mut().layout(&mut tree, &renderer, &limits);
    let mut texts = Texts(Vec::new());
    view.as_widget_mut()
        .operate(&mut tree, Layout::new(&node), &renderer, &mut texts);
    texts.0
}

#[test]
fn home_shows_the_same_week_total_as_the_log_time_page() {
    use chrono::{Local, TimeZone};
    let (mut app, home) = calm_app("logtime-home-total");
    app.c.week_start = 0;
    // Wednesday Dec 16; Attendo disconnected with Keep hours, which kept
    // Tuesday's 3 counted hours. Log time counts them in the week.
    app.logtime.snap.as_of = Local
        .with_ymd_and_hms(2026, 12, 16, 12, 0, 0)
        .unwrap()
        .timestamp();
    app.logtime.snap.today_weekday = 2;
    let tuesday = chrono::NaiveDate::from_ymd_opt(2026, 12, 15).unwrap();
    let kept = std::sync::Arc::make_mut(&mut app.attendo.days)
        .entry(tuesday)
        .or_default();
    kept.seconds = Some(3 * 3600);
    kept.counted = Some(true);
    let week = app.log_time_hours().week.total_secs;
    assert_eq!(week, 3 * 3600, "the Log time page");
    let _ = app.update(Msg::Tab(Tab::Home));
    let texts = window_texts(&app);
    let totals: Vec<_> = texts.iter().filter(|t| t.ends_with(" this week")).collect();
    assert!(!totals.is_empty(), "Home shows the week: {texts:?}");
    let expected = format!("{} this week", sauron::logtime::format_hm(week, true));
    for total in totals {
        assert_eq!(*total, expected);
    }
    drop(app);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn log_time_starts_once_its_folder_can_be_made() {
    use iced::advanced::subscription::into_recipes;
    use iced::futures::StreamExt;
    use std::os::unix::fs::PermissionsExt;
    let (mut app, home) = home_app("logtime-retry");
    // The folder above Sauron's own, closed: nothing can be made in it, as
    // on a full disk.
    let closed = std::env::temp_dir().join(format!("sg-logtime-closed-{}", std::process::id()));
    let paths = AppPaths::from_home(closed.clone());
    let share = paths.data_dir.parent().unwrap().to_path_buf();
    std::fs::create_dir_all(&share).unwrap();
    let mode = |m| std::fs::set_permissions(&share, std::fs::Permissions::from_mode(m)).unwrap();
    mode(0o500);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let _in = runtime.enter();
    let watch = super::super::subscriptions::logtime_watch(paths, sauron::logins::own_user());
    let recipe = into_recipes(watch).pop().unwrap();
    let mut messages = recipe.stream(iced::futures::stream::empty().boxed());
    let mut next = || {
        runtime
            .block_on(async {
                tokio::time::timeout(Duration::from_secs(30), messages.next()).await
            })
            .expect("a message in time")
            .unwrap()
    };
    let _ = app.update(next());
    assert_eq!(app.logtime.snap.saving, sauron::logtime::Saving::Failed);
    mode(0o700);
    // It may have failed once more meanwhile.
    while app.logtime.snap.saving == sauron::logtime::Saving::Failed {
        let _ = app.update(next());
    }
    assert!(app.logtime.shutdown.is_some(), "it runs");
    drop(messages);
    std::fs::remove_dir_all(closed).unwrap();
    std::fs::remove_dir_all(home).unwrap();
}
