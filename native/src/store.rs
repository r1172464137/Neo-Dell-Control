use crate::{
    battery::{self, History, Limits, Monitor},
    demo,
    fan::{Layout, Plan},
    model::{Attributes, Command, Frame, Point, Reply, Thermal},
    platform,
    profiles::{Preferences, Profile, Settings, SourceTracker},
};
use chrono::Local;
use nsh_core::prelude::*;
use std::{
    collections::VecDeque,
    env,
    path::PathBuf,
    sync::mpsc,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    Home,
    Fans,
    Battery,
    Profiles,
    Device,
    Advanced,
    Settings,
}

impl Page {
    pub const NAVIGATION: [Self; 5] = [
        Self::Home,
        Self::Fans,
        Self::Battery,
        Self::Profiles,
        Self::Device,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Home => "概览",
            Self::Fans => "风扇控制",
            Self::Battery => "电源和电池",
            Self::Profiles => "方案",
            Self::Device => "设备与支持",
            Self::Settings => "设置",
            Self::Advanced => "高级设置",
        }
    }
}

#[derive(Clone, Copy)]
pub struct Store {
    pub demo: bool,
    pub page: Signal<Page>,
    pub expanded: Signal<bool>,
    pub frame: Signal<Frame>,
    pub layout: Memo<Layout>,
    pub prefs: Signal<Preferences>,
    pub samples: Signal<VecDeque<Point>>,
    pub history: Signal<History>,
    pub runtime: Signal<Option<u32>>,
    pub limits: Signal<Option<Limits>>,
    pub attributes: Signal<Attributes>,
    pub unlocked: Signal<bool>,
    pub tag: Signal<String>,
    pub diagnostics: Signal<String>,
    pub message: Signal<String>,
    pub busy: Signal<bool>,
    pub confirming: Signal<bool>,
    pending: Signal<usize>,
    pub fixed: Signal<Plan>,
    pub curves: Signal<Plan>,
    pub curve_mode: Signal<bool>,
    pub selected_profile: Signal<String>,
    pub thermal: Signal<Option<Thermal>>,
    pub bank: Signal<usize>,
    pub hidden: Signal<bool>,
    pub requests: Stored<mpsc::Sender<Command>>,
    state: Stored<LocalState>,
}

struct LocalState {
    settings: Settings,
    path: Option<PathBuf>,
    monitor: Monitor,
    source: SourceTracker,
    alerts: crate::desktop::Alerts,
    start: Instant,
    demo: bool,
}

pub fn appearance(key: &str) -> Appearance {
    match key {
        "light" => Appearance::Light,
        "dark" => Appearance::Dark,
        _ => Appearance::System,
    }
}

pub fn requested_theme() -> Option<&'static str> {
    env::args_os().find_map(|arg| match arg.to_str() {
        Some("--light") => Some("light"),
        Some("--dark") => Some("dark"),
        _ => None,
    })
}

pub fn is_demo() -> bool {
    env::args_os().any(|arg| arg == "--demo") || env::var_os("NEO_DELL_DEMO").is_some()
}

impl Store {
    pub fn new() -> Self {
        let demo = is_demo();
        let mut path = data_dir()
            .filter(|_| !demo)
            .map(|dir| dir.join("control.json"));
        let mut startup_error = String::new();
        let mut settings = match path.as_deref().map(Settings::load).transpose() {
            Ok(found) => found.unwrap_or_default(),
            Err(error) => {
                path = None;
                startup_error = format!("无法读取本地设置，已保留原文件。{error}");
                Settings::default()
            }
        };
        if let Some(choice) = requested_theme() {
            settings.preferences.appearance = choice.into();
        }
        let prefs = signal(settings.preferences.clone());
        let initial = match demo {
            true => demo::frame(),
            false => Frame::default(),
        };
        let new_plan = |curves| match initial.layout.controllable() {
            true => Plan::new(&initial.layout, curves),
            false => Plan::default(),
        };
        let fixed = signal(new_plan(false));
        let curves = signal(new_plan(true));
        let frame = signal(initial);
        let layout = computed(move || frame.with(|f| f.layout.clone()));
        let (send, receive) = mpsc::channel();
        let (reply, answers) = async_channel::unbounded();
        let state = stored(LocalState {
            path,
            settings,
            monitor: Monitor::default(),
            source: SourceTracker::default(),
            alerts: Default::default(),
            start: Instant::now(),
            demo,
        });
        let samples = match demo {
            true => (-1200..=0)
                .map(|i| demo::point(f64::from(i) / 2.0))
                .collect(),
            false => VecDeque::new(),
        };
        let store = Self {
            demo,
            page: signal(Page::Home),
            expanded: signal(false),
            frame,
            layout,
            prefs,
            samples: signal(samples),
            history: signal(History::new()),
            runtime: signal(None),
            limits: signal(None),
            attributes: signal(Attributes::new()),
            unlocked: signal(false),
            tag: signal(String::new()),
            diagnostics: signal(String::new()),
            message: signal(startup_error),
            busy: signal(false),
            confirming: signal(false),
            pending: signal(0),
            fixed,
            curves,
            curve_mode: signal(false),
            selected_profile: signal(String::new()),
            thermal: signal(None),
            bank: signal(0),
            hidden: signal(false),
            requests: stored(send),
            state,
        };
        let (done, finished) = async_channel::bounded(1);
        std::thread::spawn(move || {
            platform::run(demo, receive, reply);
            let _ = done.send_blocking(());
        });
        let shutdown = store.requests.with(|tx| tx.clone());
        nsh_core::element::desktop::on_app_quit(move || {
            let _ = shutdown.send(Command::Exit);
            let finished = finished.clone();
            async move {
                let _ = finished.recv().await;
            }
        });
        spawn(async move {
            while let Ok(reply) = answers.recv().await {
                batch(|| store.receive(reply));
            }
        });
        set_timeout(Duration::ZERO, move || {
            let scheme = computed(move || prefs.with(|p| appearance(&p.appearance)));
            effect(move || set_color_scheme(scheme.get()));
            store.send(Command::Poll { gpu: true });
        });
        set_interval(Duration::from_millis(750), move || {
            if store.pending.get_untracked() == 0 {
                store.send(Command::Poll {
                    gpu: !store.hidden.get_untracked()
                        && matches!(store.page.get_untracked(), Page::Home | Page::Battery),
                });
            }
        });
        let sender = store.requests.with(|s| s.clone());
        cleanup(move || {
            let _ = sender.send(Command::Exit);
        });
        store
    }

    pub fn open(self, page: Page) {
        self.page.set(page);
        self.expanded.set(false);
        self.message.set(String::new());
        self.tag.set(String::new());
        match page {
            Page::Battery if self.frame.with(Frame::idle) => self.send(Command::Charge(None)),
            Page::Advanced => self.send(Command::Attributes(None)),
            _ => {}
        }
    }

    fn update_layout(self, layout: &Layout) {
        self.bank.set(0);
        self.unlocked.set(false);
        self.attributes.set(Attributes::new());
        self.limits.set(None);
        self.diagnostics.set(String::new());
        self.selected_profile.set(String::new());
        self.thermal.set(None);
        self.curve_mode.set(false);
        if !layout.controllable() {
            self.fixed.set(Plan::default());
            self.curves.set(Plan::default());
            return;
        }
        self.fixed.set(Plan::new(layout, false));
        self.curves.set(Plan::new(layout, true));
    }

    pub fn draft(self) -> Signal<Plan> {
        match self.curve_mode.get() {
            true => self.curves,
            false => self.fixed,
        }
    }

    pub fn load(self, profile: Profile) {
        self.selected_profile.set(profile.name);
        self.thermal.set(profile.thermal);
        self.curve_mode.set(profile.plan.curves());
        self.draft().set(profile.plan);
    }

    pub fn apply(self, profile: Profile) {
        self.load(profile);
        self.send(Command::Apply(
            Box::new(self.layout.get()),
            self.draft().get(),
            self.thermal.get(),
        ));
    }

    pub fn send(self, command: Command) {
        if !matches!(command, Command::Poll { .. }) {
            self.message.set(String::new());
            self.busy.set(true);
        }
        self.pending.update(|count| *count += 1);
        if self.requests.with(|tx| tx.send(command)).is_err() {
            self.busy.set(false);
            self.message.set("硬件服务已断开".into());
        }
    }

    pub fn change(self, change: impl FnOnce(&mut Preferences)) {
        self.prefs.update(change);
        self.persist();
    }

    fn persist(self) {
        let result = self.state.with(|local| {
            local.settings.preferences = self.prefs.get_untracked();
            local.path.as_deref().map(|path| local.settings.write(path))
        });
        if let Some(Err(error)) = result {
            self.message.set(format!("未能保存设置。{error}"));
        }
    }

    fn receive(self, reply: Reply) {
        match reply {
            Reply::Frame(frame) => self.observe(*frame),
            Reply::Charge(limits) => self.limits.set(limits),
            Reply::Attributes(items) => {
                if items.is_empty() {
                    self.unlocked.set(false);
                }
                self.attributes.set(items);
            }
            Reply::Tag(tag) => self.tag.set(tag),
            Reply::Diagnostics(report) => self.diagnostics.set(report),
            Reply::Error(message) => self.message.set(message),
            Reply::Done => {
                self.pending.update(|count| *count -= 1);
                if self.pending.get_untracked() == 0 {
                    self.busy.set(false);
                }
            }
        }
    }

    fn observe(self, frame: Frame) {
        let now = self.state.with(|local| local.start.elapsed());
        let old_layout = self.layout.get_untracked();
        if old_layout != frame.layout {
            self.update_layout(&frame.layout);
        }
        self.samples.update(|samples| {
            let at = now.as_secs_f64();
            if !self.demo || at >= 1.0 {
                samples.push_back(Point::sample(at, &frame));
                while samples.front().is_some_and(|p| p.at < at - 600.0) {
                    samples.pop_front();
                }
            }
        });
        let (save, switched) = self.state.with(|local| {
            let battery = frame.battery.as_ref();
            let previous = local.monitor.pack.clone();
            self.runtime.set(
                local
                    .monitor
                    .observe(now, &frame.layout.model, battery, frame.ac),
            );
            let mut save = false;
            if let Some(full) = battery.and_then(|pack| pack.full_wh) {
                let records = local
                    .settings
                    .history
                    .entry(local.monitor.pack.clone())
                    .or_default();
                let today = Local::now().date_naive();
                if local.demo && records.is_empty() {
                    for offset in (1..90).rev() {
                        let wh = 72.0 + offset as f64 * 0.035;
                        records.insert(today - chrono::Days::new(offset), wh);
                    }
                }
                save = battery::record(records, today, full);
            }
            if save || previous != local.monitor.pack {
                self.history.set(
                    local
                        .settings
                        .history
                        .get(&local.monitor.pack)
                        .cloned()
                        .unwrap_or_default(),
                );
            }
            (save, local.source.observe(now, frame.ac))
        });
        if save {
            self.persist();
        }
        if frame.session.message != self.frame.with(|f| f.session.message.clone())
            && !frame.session.message.is_empty()
        {
            self.message.set(frame.session.message.clone());
        }
        let prefs = self.prefs.get_untracked();
        if !self.demo {
            self.state
                .with(|state| state.alerts.observe(now, &prefs, &frame, switched));
        }
        self.frame.set(frame);
        if let Some(ac) = switched {
            if prefs.auto_switch
                && !self.confirming.get_untracked()
                && !self.busy.get_untracked()
                && let Some(profile) = prefs.assigned(ac, &self.layout.get_untracked())
            {
                self.apply(profile.clone());
            }
        }
    }
}
