mod dusk;
mod engine;
mod grouping;
mod material;
mod platform;
mod rail;
mod store;

use engine::{Event, Request, TabId};
use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, Div, Entity, FocusHandle, Focusable,
    KeyDownEvent, MouseButton, ObjectFit, Point, RenderImage, ScrollEvent, TitlebarOptions, Window,
    WindowBackgroundAppearance, WindowBounds, WindowOptions, div, img, point, prelude::*, px, rgb,
    rgba, size,
};
use gpui_kit as gpui;
use gpui_kit::assets::IconName;
use gpui_kit::base::motion::{Easing, Presence, Transition};
use gpui_kit::component::{
    Icon as KitIcon, Root, Sizable, Theme, ThemeMode,
    input::{Input, InputEvent, InputState},
};
use grouping::{Group, Model, TabSummary};
use material::Icon;
use platform::Plate;
use rail::{Dial, Rail};
use std::{
    collections::HashMap,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};
use store::{Store, Visit};
use url::Url;

const INK: u32 = 0xf1f3f4;
const MUTED: u32 = 0xbec6d9;
const CHROME: f32 = 36.0;
const SURFACE: u32 = 0x181e2c;

struct Tab {
    id: TabId,
    title: String,
    url: String,
    visit: Option<u64>,
    frame: Option<Arc<RenderImage>>,
    preview: Option<Arc<RenderImage>>,
}

impl Tab {
    fn blank(id: TabId) -> Self {
        Self {
            id,
            title: "New tab".into(),
            url: "about:blank".into(),
            visit: None,
            frame: None,
            preview: None,
        }
    }
}

struct Browser {
    worker: engine::Worker,
    next_tab: TabId,
    events: mpsc::Receiver<Event>,
    tabs: Vec<Tab>,
    active: usize,
    store: Store,
    visits: Vec<Visit>,
    previews: HashMap<u64, Option<Arc<RenderImage>>>,
    icons: HashMap<String, Option<Icon>>,
    glass: platform::Glass,
    landscape: Arc<RenderImage>,
    frost: Arc<RenderImage>,
    focus: FocusHandle,
    address: Entity<InputState>,
    search_open: bool,
    model: Option<Model>,
    groups: HashMap<TabId, String>,
    grouping: bool,
    group_status: Option<String>,
    ready: bool,
    error: Option<String>,
    dwell: Option<(Rail, u64)>,
    dwell_id: u64,
    dial: Option<Dial>,
    animating: bool,
    pointer_dial: bool,
    exiting_dial: Option<Dial>,
    last_detent: Option<Instant>,
    page_size: (u32, u32),
    resize_requested: (u32, u32),
    reduced_motion: bool,
}

impl Browser {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (worker, events) = engine::spawn();
        let store = Store::new();
        let visits = store.visits();
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let address = cx.new(|cx| InputState::new(window, cx).placeholder("Search or enter a URL"));
        cx.subscribe_in(
            &address,
            window,
            |browser, input, event, window, cx| match event {
                InputEvent::PressEnter { .. } => {
                    browser.submit(input.read(cx).value().to_string(), window, cx)
                }
                InputEvent::Focus => {
                    browser.close_dial();
                    cx.notify();
                }
                InputEvent::Blur => {
                    browser.search_open = false;
                    cx.notify();
                }
                _ => {}
            },
        )
        .detach();
        let (model, group_status) = match Model::from_env(&store.env_file()) {
            Ok(model) => (model, None),
            Err(error) => (None, Some(format!("Grouping configuration: {error}"))),
        };
        cx.spawn_in(window, async move |view, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(24))
                    .await;
                if view
                    .update_in(cx, |browser, window, cx| browser.receive(window, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        Self {
            worker,
            next_tab: 1,
            events,
            tabs: vec![Tab::blank(0)],
            active: 0,
            store,
            visits,
            previews: HashMap::new(),
            icons: HashMap::new(),
            glass: platform::Glass::default(),
            landscape: dusk::landscape(),
            frost: material::frosted(None),
            focus,
            address,
            search_open: false,
            model,
            groups: HashMap::new(),
            grouping: false,
            group_status,
            ready: false,
            error: None,
            dwell: None,
            dwell_id: 0,
            dial: None,
            animating: false,
            pointer_dial: false,
            exiting_dial: None,
            last_detent: None,
            page_size: (1040, 620),
            resize_requested: (0, 0),
            reduced_motion: platform::reduce_motion(),
        }
    }

    fn send(&mut self, request: Request) {
        let _ = self.worker.requests.send(request);
    }

    fn receive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        while let Ok(event) = self.events.try_recv() {
            match event {
                Event::Ready => self.ready = true,
                Event::TabOpened(id) => self.tabs.push(Tab::blank(id)),
                Event::Error(error) => self.error = Some(error),
                Event::Icon { url, image } => {
                    let key = site_key(&url);
                    self.store.save_icon(&key, &image);
                    self.icons.insert(key, Some(material::icon(&image)));
                }
                Event::Page {
                    id,
                    url,
                    title,
                    new_visit,
                } => {
                    let Some(index) = self.tabs.iter().position(|tab| tab.id == id) else {
                        continue;
                    };
                    let tab = &mut self.tabs[index];
                    let title = if url == "about:blank" {
                        "New tab".to_owned()
                    } else if title.trim().is_empty() {
                        site_label(&url)
                    } else {
                        title
                    };
                    if new_visit {
                        self.groups.remove(&id);
                        tab.frame = None;
                        tab.preview = None;
                        tab.visit = None;
                        if url != "about:blank" {
                            let visit_id = self.visits.last().map_or(0, |visit| visit.id + 1);
                            self.visits.push(Visit {
                                id: visit_id,
                                url: url.clone(),
                                title: title.clone(),
                            });
                            tab.visit = Some(visit_id);
                            if let Err(error) = self.store.save(&self.visits) {
                                self.error =
                                    Some(format!("Could not save browsing history. {error}"));
                            }
                        }
                    } else if let Some(visit) = tab
                        .visit
                        .and_then(|id| self.visits.iter_mut().find(|visit| visit.id == id))
                        && visit.title != title
                    {
                        visit.title.clone_from(&title);
                        let _ = self.store.save(&self.visits);
                    }
                    tab.url = url;
                    tab.title = title;
                    if index == self.active && !self.address.focus_handle(cx).is_focused(window) {
                        let address = display_address(&tab.url);
                        self.set_address(address, window, cx);
                    }
                }
                Event::Frame {
                    id,
                    url,
                    image,
                    complete,
                } => {
                    let Some(index) = self.tabs.iter().position(|tab| tab.id == id) else {
                        continue;
                    };
                    let tab = &mut self.tabs[index];
                    if tab.url != url {
                        continue;
                    }
                    let thumbnail = image::imageops::thumbnail(image.as_ref(), 384, 256);
                    if index == self.active && tab.preview.is_none() {
                        self.frost = material::frosted(Some(&thumbnail));
                    }
                    if complete
                        && let Some(visit) = tab.visit
                        && self.previews.get(&visit).is_none_or(Option::is_none)
                    {
                        self.store.capture(visit, &thumbnail);
                        self.previews
                            .insert(visit, Some(material::texture(thumbnail.clone())));
                    }
                    tab.preview = Some(material::texture(thumbnail));
                    tab.frame = Some(material::texture(Arc::unwrap_or_clone(image)));
                }
            }
            cx.notify();
        }
    }

    fn edit(&mut self, select: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.close_dial();
        self.search_open = true;
        self.address.update(cx, |input, cx| {
            input.focus(window, cx);
            if select {
                input.select_all(window, cx);
            }
        });
        cx.notify();
    }

    fn dismiss_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_open = false;
        self.set_address(display_address(&self.tabs[self.active].url), window, cx);
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn set_address(&self, value: String, window: &mut Window, cx: &mut Context<Self>) {
        self.address
            .update(cx, |input, cx| input.set_value(value, window, cx));
    }

    fn open_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ready {
            return;
        }
        let id = self.next_tab;
        self.next_tab += 1;
        self.tabs.push(Tab::blank(id));
        self.active = self.tabs.len() - 1;
        self.set_address(String::new(), window, cx);
        self.error = None;
        self.send(Request::Open(id, "about:blank".into()));
        self.edit(false, window, cx);
    }

    fn navigate(&mut self, url: String, window: &mut Window, cx: &mut Context<Self>) {
        self.set_address(url.clone(), window, cx);
        self.search_open = false;
        self.focus.focus(window, cx);
        self.error = None;
        self.send(Request::Navigate(url));
        cx.notify();
    }

    fn submit(&mut self, value: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ready {
            return;
        }
        if let Some(url) = address_url(&value) {
            self.navigate(url, window, cx);
        } else {
            self.error = Some("Enter an HTTP or HTTPS address.".into());
            cx.notify();
        }
    }

    fn group_candidates(&self) -> Vec<TabSummary> {
        self.tabs
            .iter()
            .filter_map(|tab| {
                let url = Url::parse(&tab.url).ok()?;
                let host = url.host_str()?;
                Some(TabSummary {
                    id: tab.id,
                    title: tab.title.chars().take(180).collect(),
                    host: host.into(),
                })
            })
            .collect()
    }

    fn group_tabs(&mut self, cx: &mut Context<Self>) {
        let Some(model) = self.model.clone() else {
            return;
        };
        if self.grouping {
            return;
        }
        let tabs = self.group_candidates();
        if tabs.len() < 2 {
            self.group_status = Some("Open at least two sites to group tabs.".into());
            cx.notify();
            return;
        }
        self.grouping = true;
        self.group_status = None;
        let request = tabs.clone();
        let task = cx
            .background_executor()
            .spawn(async move { model.group(&request) });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |browser, cx| {
                browser.grouping = false;
                browser.group_status = match result {
                    Ok(groups) if browser.group_candidates() == tabs => {
                        let count = groups.len();
                        browser.apply_groups(groups);
                        Some(match count {
                            0 => "No related tabs found.".into(),
                            1 => "Grouped tabs into 1 group.".into(),
                            _ => format!("Grouped tabs into {count} groups."),
                        })
                    }
                    Ok(_) => Some("Tabs changed. Group them again to use the current set.".into()),
                    Err(error) => Some(error.to_string()),
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn apply_groups(&mut self, groups: Vec<Group>) {
        let selected = self.tabs[self.active].id;
        self.groups.clear();
        let mut positions = HashMap::new();
        for (position, group) in groups.into_iter().enumerate() {
            for tab in group.tabs {
                positions.insert(tab, position);
                self.groups.insert(tab, group.name.clone());
            }
        }
        self.tabs
            .sort_by_key(|tab| positions.get(&tab.id).copied().unwrap_or(usize::MAX));
        self.active = self
            .tabs
            .iter()
            .position(|tab| tab.id == selected)
            .unwrap_or_default();
        self.close_dial();
    }

    fn close_dial(&mut self) {
        self.dwell = None;
        self.dial = None;
        self.last_detent = None;
        self.pointer_dial = false;
        self.exiting_dial = None;
    }

    fn leave_rail(&mut self, cx: &mut Context<Self>) {
        self.dwell = None;
        self.last_detent = None;
        if self.pointer_dial && !self.reduced_motion {
            if let Some(dial) = self.dial.take() {
                self.exiting_dial = Some(dial);
            }
        } else {
            self.close_dial();
        }
        cx.notify();
    }

    fn hover_rail(&mut self, rail: Rail, window: &mut Window, cx: &mut Context<Self>) {
        if self.search_open
            || self.dial.as_ref().is_some_and(|dial| dial.rail == rail)
            || self.dwell.is_some_and(|(pending, _)| pending == rail)
        {
            return;
        }
        let resuming = self.exiting_dial.take().filter(|dial| dial.rail == rail);
        self.close_dial();
        if rail == Rail::Tabs {
            self.dial = Some(resuming.unwrap_or_else(|| Dial::new(rail, self.active)));
            self.pointer_dial = true;
            cx.notify();
            return;
        }
        self.dwell_id += 1;
        let token = self.dwell_id;
        self.dwell = Some((rail, token));
        cx.spawn_in(window, async move |view, cx| {
            cx.background_executor().timer(rail::DWELL).await;
            let _ = view.update_in(cx, |browser, window, cx| {
                if browser.dwell != Some((rail, token)) {
                    return;
                }
                browser.dwell = None;
                if window.is_window_active() && !browser.address.focus_handle(cx).is_focused(window)
                {
                    let index = browser.tabs[browser.active]
                        .visit
                        .and_then(|id| browser.visits.iter().position(|visit| visit.id == id))
                        .unwrap_or_else(|| browser.visits.len().saturating_sub(1));
                    browser.dial = Some(Dial::new(rail, index));
                    browser.pointer_dial = true;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn len(&self, rail: Rail) -> usize {
        match rail {
            Rail::Timeline => self.visits.len(),
            Rail::Tabs => self.tabs.len(),
        }
    }

    fn move_rail(
        &mut self,
        rail: Rail,
        event: &ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let len = self.len(rail);
        let Some(dial) = self.dial.as_mut().filter(|dial| dial.rail == rail) else {
            return;
        };
        if len == 0 {
            return;
        }
        let delta = event.delta.pixel_delta(px(46.0));
        let dx = delta.x.to_f64() as f32;
        let dy = delta.y.to_f64() as f32;
        let pixels = match rail {
            Rail::Timeline if dx.abs() > dy.abs() => dx,
            _ => dy,
        };
        if pixels == 0.0 {
            return;
        }
        let before = dial.index(len);
        dial.scroll(
            -pixels / if rail == Rail::Timeline { 64.0 } else { 52.0 },
            len,
            self.reduced_motion,
            event.delta.precise(),
        );
        if self.reduced_motion && before != dial.index(len) {
            self.detent();
        }
        self.animate(window, cx);
        cx.stop_propagation();
        cx.notify();
    }

    fn detent(&mut self) {
        let now = Instant::now();
        if self
            .last_detent
            .is_none_or(|last| now.duration_since(last) >= Duration::from_millis(34))
        {
            platform::detent();
            self.last_detent = Some(now);
        }
    }

    fn animate(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.animating || self.reduced_motion {
            return;
        }
        self.animating = true;
        let view = cx.weak_entity();
        window.on_next_frame(move |window, cx| {
            let _ = view.update(cx, |browser, cx| {
                browser.animating = false;
                let Some(rail) = browser.dial.as_ref().map(|dial| dial.rail) else {
                    return;
                };
                let len = browser.len(rail);
                let dial = browser.dial.as_mut().unwrap();
                let before = dial.index(len);
                let moving = dial.step(Instant::now());
                if before != dial.index(len) {
                    browser.detent();
                }
                if moving {
                    browser.animate(window, cx);
                }
                cx.notify();
            });
        });
    }

    fn select(
        &mut self,
        rail: Rail,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.ready || !self.dial.as_ref().is_some_and(|dial| dial.rail == rail) {
            return false;
        }
        match rail {
            Rail::Timeline => {
                let Some(visit) = self.visits.get(index) else {
                    return false;
                };
                let url = visit.url.clone();
                self.navigate(url, window, cx);
            }
            Rail::Tabs => {
                let Some(tab) = self.tabs.get(index) else {
                    return false;
                };
                self.active = index;
                let address = display_address(&tab.url);
                let id = tab.id;
                self.set_address(address, window, cx);
                self.focus.focus(window, cx);
                self.error = None;
                self.send(Request::Select(id));
            }
        }
        self.close_dial();
        cx.notify();
        true
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        let primary = if cfg!(target_os = "macos") {
            key.modifiers.platform
        } else {
            key.modifiers.control
        };
        let in_address = self.address.focus_handle(cx).is_focused(window);
        if primary {
            match key.key.as_str() {
                "q" => return cx.quit(),
                "l" => return self.edit(true, window, cx),
                "t" => return self.open_tab(window, cx),
                "r" => {
                    self.send(Request::Reload);
                    return;
                }
                "[" => {
                    self.send(Request::Back);
                    return;
                }
                "]" => {
                    self.send(Request::Forward);
                    return;
                }
                "1" | "2" if !in_address => {
                    let rail = if key.key == "1" {
                        Rail::Timeline
                    } else {
                        Rail::Tabs
                    };
                    let index = if rail == Rail::Timeline {
                        self.visits.len().saturating_sub(1)
                    } else {
                        self.active
                    };
                    self.close_dial();
                    self.dial = Some(Dial::new(rail, index));
                    cx.notify();
                    return;
                }
                _ => return,
            }
        }
        if self.search_open || in_address {
            if key.key == "escape" {
                self.dismiss_search(window, cx);
            }
            return;
        }
        if let Some(rail) = self.dial.as_ref().map(|dial| dial.rail) {
            let len = self.len(rail);
            let dial = self.dial.as_mut().unwrap();
            match key.key.as_str() {
                "escape" => self.close_dial(),
                "enter" if rail == Rail::Timeline && len > 0 => {
                    let index = dial.index(len);
                    self.select(rail, index, window, cx);
                }
                "left" | "up" => dial.scroll(-1.0, len, true, false),
                "right" | "down" => dial.scroll(1.0, len, true, false),
                _ => {}
            }
            cx.notify();
            return;
        }
        let special = match key.key.as_str() {
            "backspace" => Some("\u{E003}"),
            "tab" => Some("\u{E004}"),
            "enter" => Some("\u{E007}"),
            "escape" => Some("\u{E00C}"),
            "left" => Some("\u{E012}"),
            "up" => Some("\u{E013}"),
            "right" => Some("\u{E014}"),
            "down" => Some("\u{E015}"),
            "delete" => Some("\u{E017}"),
            _ => None,
        };
        if let Some(character) = special.or(key.key_char.as_deref()) {
            self.send(Request::Key(character.to_owned()));
        }
    }
}

fn display_address(url: &str) -> String {
    if url == "about:blank" {
        String::new()
    } else {
        url.to_owned()
    }
}

fn address_url(input: &str) -> Option<String> {
    let input = input.trim();
    if input.is_empty() {
        return None;
    }
    if let Ok(url) = Url::parse(input)
        && matches!(url.scheme(), "http" | "https")
        && url.host().is_some()
    {
        return Some(url.into());
    }
    if input.contains("://")
        || input.starts_with("about:")
        || input.starts_with("file:")
        || input.starts_with("javascript:")
    {
        return None;
    }
    if !input.contains(char::is_whitespace)
        && (input.contains('.') || input.starts_with("localhost:"))
    {
        return Url::parse(&format!("https://{input}")).ok().map(Into::into);
    }
    let mut search = Url::parse("https://duckduckgo.com/").unwrap();
    search.query_pairs_mut().append_pair("q", input);
    Some(search.into())
}

fn site_label(url: &str) -> String {
    Url::parse(url)
        .ok()
        .and_then(|url| {
            url.host_str()
                .map(|host| host.trim_start_matches("www.").to_owned())
        })
        .unwrap_or_else(|| url.to_owned())
}

fn site_key(url: &str) -> String {
    Url::parse(url)
        .ok()
        .map(|url| url.origin().ascii_serialization())
        .unwrap_or_else(|| url.to_owned())
}

fn place(x: f32, y: f32, width: f32, height: f32) -> Div {
    div()
        .absolute()
        .left(px(x))
        .top(px(y))
        .w(px(width))
        .h(px(height))
}

fn label(text: impl Into<gpui::SharedString>, size: f32, color: u32) -> Div {
    div()
        .text_size(px(size))
        .text_color(rgb(color))
        .child(text.into())
}

fn center() -> Div {
    div().flex().items_center().justify_center()
}

fn plate(x: f32, y: f32, width: f32, height: f32, radius: f32) -> Plate {
    Plate {
        x,
        y,
        width,
        height,
        radius,
    }
}

#[derive(Clone, Copy)]
struct Layout {
    top: Plate,
    timeline: Plate,
    history: Plate,
    side: Plate,
    tab_rail: Plate,
    page_width: f32,
    page_height: f32,
}

impl Layout {
    fn new(width: f32, height: f32) -> Self {
        let top = plate(0.0, 0.0, width, CHROME, 0.0);
        let side = plate(0.0, CHROME, CHROME, height - CHROME - 30.0, 0.0);
        let tab_rail = plate(
            0.0,
            side.y + (side.height - 264.0) / 2.0,
            CHROME,
            264.0,
            0.0,
        );
        let leading = if cfg!(target_os = "macos") { 78.0 } else { 0.0 };
        let timeline = plate(leading, 0.0, width - 2.0 * leading, CHROME, 0.0);
        let history = plate(width - 38.0, 0.0, 32.0, CHROME, 0.0);
        Self {
            top,
            timeline,
            history,
            side,
            tab_rail,
            page_width: width - CHROME,
            page_height: height - CHROME,
        }
    }

    fn search(&self) -> Plate {
        let width = (self.top.width - 96.0).min(432.0);
        plate(
            (self.top.width - width) / 2.0,
            4.0,
            width,
            CHROME - 8.0,
            9.0,
        )
    }

    fn preview(&self, rail: Rail) -> Plate {
        match rail {
            Rail::Timeline => plate((self.top.width - 310.0) / 2.0, CHROME, 310.0, 210.0, 12.0),
            Rail::Tabs => plate(CHROME, self.tab_rail.y + 16.0, 300.0, 232.0, 14.0),
        }
    }

    fn reveal(&self, rail: Rail, progress: f32) -> Plate {
        let mut panel = self.preview(rail);
        match rail {
            Rail::Tabs => panel.width *= progress,
            Rail::Timeline => panel.height *= progress,
        }
        panel
    }

    fn timeline_trigger(&self, x: f32, y: f32) -> bool {
        within(x, y, self.history, 2.0)
            || (within(x, y, self.timeline, 0.0)
                && (y <= 5.0 || (x - self.top.width / 2.0).abs() > 126.0))
    }

    fn contains_rail(&self, rail: Rail, x: f32, y: f32) -> bool {
        within(x, y, self.preview(rail), 3.0)
            || match rail {
                Rail::Timeline => within(x, y, self.top, 0.0),
                Rail::Tabs => within(x, y, self.side, 0.0),
            }
    }
}

fn glyph(name: IconName, color: u32) -> KitIcon {
    KitIcon::new(name)
        .with_size(px(14.0))
        .text_color(rgb(color))
}

impl Browser {
    fn icon(&mut self, url: &str, blur: usize) -> Div {
        let tile = center().size_full();
        if url == "about:blank" {
            return tile.child(glyph(IconName::Search, INK));
        }
        let key = site_key(url);
        let icon = self
            .icons
            .entry(key.clone())
            .or_insert_with(|| self.store.icon(&key).map(|pixels| material::icon(&pixels)));
        if let Some(icon) = icon {
            return tile.child(img(icon[blur.min(3)].clone()).size_full());
        }
        let initial = site_label(url)
            .chars()
            .next()
            .unwrap_or('?')
            .to_ascii_uppercase();
        tile.child(
            center()
                .size(px(17.))
                .rounded(px(5.))
                .bg(rgb(0xc6d4ef))
                .child(
                    label(initial.to_string(), 11., SURFACE)
                        .font_weight(gpui::FontWeight::SEMIBOLD),
                ),
        )
    }

    fn rail_item(&self, rail: Rail, index: usize) -> (&str, &str) {
        match rail {
            Rail::Timeline => (&self.visits[index].title, &self.visits[index].url),
            Rail::Tabs => (&self.tabs[index].title, &self.tabs[index].url),
        }
    }

    fn rail_contents(
        &mut self,
        rail: Rail,
        position: f32,
        selected: usize,
        p: Plate,
        cx: &mut Context<Self>,
    ) -> Div {
        let len = self.len(rail);
        let mut contents = place(p.x, p.y, p.width, p.height);
        if len == 0 {
            contents = contents.child(center().size_full().child(label(
                "No visits yet",
                12.0,
                MUTED,
            )));
            return contents;
        }
        let (title, _) = self.rail_item(rail, selected);
        let title = title.to_owned();
        let horizontal = rail == Rail::Timeline;
        let center_x = p.width / 2.0;
        let center_y = p.height / 2.0;
        let radius = if horizontal {
            ((center_x - 115.0) / 40.0).floor().max(1.0) as usize
        } else {
            (center_y / 34.0).floor() as usize
        };
        let icon_size = 26.0;
        let start = selected.saturating_sub(radius + 1);
        let end = (selected + radius + 2).min(len);
        for index in start..end {
            if index == selected && horizontal {
                continue;
            }
            let offset = index as f32 - position;
            let distance = offset.abs();
            let blur = (distance * 0.85).floor() as usize;
            let fade = if horizontal {
                ((distance - 0.5) * 2.0).clamp(0., 1.)
            } else {
                (3.5 - distance).clamp(0., 1.)
            };
            let alpha = (1.04 - distance * 0.15).clamp(0.18, 1.) * fade;
            let (_, url) = self.rail_item(rail, index);
            let url = url.to_owned();
            let icon = self.icon(&url, blur);
            let (x, y) = if horizontal {
                (
                    center_x + offset.signum() * 118.0 + offset * 34.0 - 13.0,
                    center_y - 13.0,
                )
            } else {
                (
                    center_x - icon_size / 2.0,
                    center_y + offset * 34.0 - icon_size / 2.0,
                )
            };
            if x < 0.0 || x + icon_size > p.width || y < 2.0 || y + icon_size > p.height - 2.0 {
                continue;
            }
            contents = contents.child(
                place(x, y, icon_size, icon_size)
                    .id(("rail-item", index))
                    .when(!horizontal && selected == index, |item| {
                        item.rounded(px(8.0))
                            .bg(rgba(0xffffff24))
                            .border_1()
                            .border_color(rgba(0xffffff21))
                    })
                    .cursor_pointer()
                    .child(icon.opacity(alpha))
                    .on_click(cx.listener(move |browser, _, window, cx| {
                        if browser.select(rail, index, window, cx) {
                            cx.stop_propagation();
                        }
                    })),
            );
        }
        if !horizontal {
            return contents;
        }
        let (_, url) = self.rail_item(rail, selected);
        let url = url.to_owned();
        let current_icon = self.icon(&url, 0);
        let width = 228.0;
        let x = center_x - width / 2.0;
        contents = contents.child(
            place(x, center_y - 13.0, width, 26.0)
                .id(("rail-center", rail as usize))
                .cursor_pointer()
                .flex()
                .items_center()
                .gap(px(5.0))
                .px(px(5.0))
                .rounded(px(7.0))
                .justify_center()
                .child(current_icon.size(px(23.0)).flex_shrink_0())
                .child(
                    label(title, 12.0, INK)
                        .min_w_0()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .pr(px(5.0)),
                )
                .on_click(cx.listener(move |browser, _, window, cx| {
                    if browser.select(rail, selected, window, cx) {
                        cx.stop_propagation();
                    }
                })),
        );
        contents
    }

    fn preview(
        &mut self,
        rail: Rail,
        index: usize,
        layout: &Layout,
        glass: bool,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if self.len(rail) == 0 {
            return None;
        }
        let (title, url) = self.rail_item(rail, index);
        let title = title.to_owned();
        let url = url.to_owned();
        let image = match rail {
            Rail::Timeline => {
                let id = self.visits[index].id;
                self.previews
                    .entry(id)
                    .or_insert_with(|| self.store.preview(id).map(material::texture))
                    .clone()
            }
            Rail::Tabs if url == "about:blank" => Some(self.landscape.clone()),
            Rail::Tabs => self.tabs[index].preview.clone(),
        };
        let Plate {
            x,
            y,
            width: w,
            height: h,
            radius,
        } = layout.preview(rail);
        let subtitle = if rail == Rail::Tabs {
            self.groups
                .get(&self.tabs[index].id)
                .map(|group| format!("{} · {group}", site_label(&url)))
        } else {
            None
        }
        .unwrap_or_else(|| site_label(&url));
        let mut thumbnail = div()
            .h(px(if rail == Rail::Tabs { 152.0 } else { 166.0 }))
            .w_full()
            .overflow_hidden()
            .rounded(px(10.0))
            .bg(rgb(0x171a1c));
        if let Some(image) = image {
            thumbnail = thumbnail.child(
                img(image)
                    .size_full()
                    .rounded(px(10.))
                    .object_fit(ObjectFit::Cover),
            );
        } else {
            thumbnail = thumbnail
                .flex()
                .items_center()
                .justify_center()
                .child(label(
                    if url == "about:blank" {
                        "New tab"
                    } else {
                        "Preview unavailable"
                    },
                    12.0,
                    MUTED,
                ));
        }
        let content = div()
            .id("website-preview")
            .flex()
            .flex_col()
            .gap(px(7.0))
            .w_full()
            .cursor_pointer()
            .on_click(cx.listener(move |browser, _, window, cx| {
                if browser.select(rail, index, window, cx) {
                    cx.stop_propagation();
                }
            }));
        let title = label(title, 14.0, INK)
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .whitespace_nowrap()
            .text_ellipsis();
        let subtitle = label(
            if url == "about:blank" {
                "Browsem".into()
            } else {
                subtitle
            },
            12.0,
            MUTED,
        )
        .whitespace_nowrap()
        .text_ellipsis();
        let content = if rail == Rail::Tabs {
            content
                .child(div().px(px(3.)).child(title).child(subtitle))
                .child(thumbnail)
        } else {
            content.items_center().child(thumbnail).child(subtitle)
        };
        let panel = place(x, y, w, h)
            .when(!glass, |panel| panel.bg(rgb(SURFACE)))
            .rounded_tr(px(radius))
            .rounded_br(px(radius))
            .p(px(12.0))
            .when(
                rail == Rail::Tabs && (self.model.is_some() || self.group_status.is_some()),
                |el| el.pb(px(32.)),
            )
            .flex()
            .flex_col()
            .justify_center();
        Some(
            if rail == Rail::Timeline {
                panel.rounded_tr(px(0.0)).rounded_bl(px(radius))
            } else {
                panel
            }
            .child(content),
        )
    }

    fn page(
        &mut self,
        layout: Layout,
        cutout: Option<Plate>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (width, height) = (layout.page_width, layout.page_height);
        let frame = self.tabs[self.active].frame.clone();
        let backdrop = frame.clone().unwrap_or_else(|| self.landscape.clone());
        let page = place(CHROME, CHROME, width, height)
            .id("web-content")
            .overflow_hidden()
            .children(
                page_regions(width, height, cutout)
                    .into_iter()
                    .map(|region| {
                        let pane = place(region.x, region.y, region.width, region.height)
                            .overflow_hidden();
                        pane.child(
                            place(-region.x, -region.y, width, height).child(
                                img(backdrop.clone())
                                    .size_full()
                                    .rounded_tl(px(12.))
                                    .object_fit(if frame.is_some() {
                                        ObjectFit::Fill
                                    } else {
                                        ObjectFit::Cover
                                    }),
                            ),
                        )
                    }),
            );
        if frame.is_none() {
            return page.child(self.start_page(cx)).into_any_element();
        }
        let page = page
            .on_click(cx.listener(move |browser, event: &ClickEvent, window, cx| {
                if browser.dial.is_some() {
                    browser.leave_rail(cx);
                }
                browser.focus.focus(window, cx);
                let (x, y) = web_point(event.position(), width, height, browser.page_size);
                browser.send(Request::Pointer { x, y, button: 0 });
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |browser, event: &gpui::MouseDownEvent, _, _| {
                    let (x, y) = web_point(event.position, width, height, browser.page_size);
                    browser.send(Request::Pointer { x, y, button: 2 });
                }),
            )
            .on_scroll(cx.listener(move |browser, event: &ScrollEvent, _, cx| {
                if browser.dial.is_some() {
                    return;
                }
                let (x, y) = web_point(event.position, width, height, browser.page_size);
                let delta = event.delta.pixel_delta(px(42.0));
                browser.send(Request::Wheel {
                    x,
                    y,
                    dx: -delta.x.to_f64().round() as i32,
                    dy: -delta.y.to_f64().round() as i32,
                });
                cx.stop_propagation();
            }));
        page.into_any_element()
    }

    fn start_page(&self, cx: &mut Context<Self>) -> Div {
        let tab = &self.tabs[self.active];
        let blank = tab.url == "about:blank";
        let status = if let Some(error) = &self.error {
            error.clone()
        } else if !self.ready {
            "Starting Ladybird…".into()
        } else if !blank {
            format!("Loading {}…", site_label(&tab.url))
        } else {
            String::new()
        };
        let hint = if cfg!(target_os = "macos") {
            "⌘ L"
        } else {
            "Ctrl L"
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_end()
            .pb(px(42.))
            .when(!status.is_empty(), |view| {
                view.child(
                    label(status, 13., INK)
                        .max_w(px(480.))
                        .text_center()
                        .px(px(14.))
                        .py(px(8.))
                        .rounded(px(12.))
                        .bg(rgba(0x101627bb)),
                )
            })
            .when(
                blank && self.ready && !self.search_open && self.error.is_none(),
                |view| {
                    view.child(
                        center()
                            .id("start-browsing")
                            .cursor_pointer()
                            .gap(px(9.))
                            .px(px(12.))
                            .h(px(34.))
                            .rounded(px(12.))
                            .hover(|style| style.bg(rgba(0xffffff12)))
                            .child(label("Search or open a site", 13., INK))
                            .child(
                                label(hint, 11., INK)
                                    .px(px(5.))
                                    .rounded(px(5.))
                                    .bg(rgba(0xffffff18)),
                            )
                            .on_click(
                                cx.listener(|browser, _, window, cx| {
                                    browser.edit(true, window, cx)
                                }),
                            ),
                    )
                },
            )
    }
}

// The browser paints around the native glass rather than placing its opaque
// webpage layer over it. Every pane samples the same full-size page texture.
fn page_regions(width: f32, height: f32, cutout: Option<Plate>) -> Vec<Plate> {
    let Some(panel) = cutout else {
        return vec![plate(0.0, 0.0, width, height, 0.0)];
    };
    let left = (panel.x - CHROME).clamp(0.0, width);
    let right = (panel.x + panel.width - CHROME).clamp(left, width);
    let top = (panel.y - CHROME).clamp(0.0, height);
    let bottom = (panel.y + panel.height - CHROME).clamp(top, height);
    [
        plate(0.0, 0.0, width, top, 0.0),
        plate(0.0, bottom, width, height - bottom, 0.0),
        plate(0.0, top, left, bottom - top, 0.0),
        plate(right, top, width - right, bottom - top, 0.0),
    ]
    .into_iter()
    .filter(|pane| pane.width > 0.0 && pane.height > 0.0)
    .collect()
}

fn web_point(point: Point<gpui::Pixels>, width: f32, height: f32, size: (u32, u32)) -> (i32, i32) {
    let x = ((point.x.to_f64() as f32 - CHROME) / width * size.0 as f32)
        .clamp(0.0, size.0.saturating_sub(1) as f32);
    let y = ((point.y.to_f64() as f32 - CHROME) / height * size.1 as f32)
        .clamp(0.0, size.1.saturating_sub(1) as f32);
    (x as i32, y as i32)
}

impl Render for Browser {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let size = window.viewport_size();
        let width = size.width.to_f64() as f32;
        let height = size.height.to_f64() as f32;
        let layout = Layout::new(width, height);
        let page_size = (
            layout.page_width.round() as u32,
            layout.page_height.round() as u32,
        );
        if self.ready && page_size != self.resize_requested {
            self.resize_requested = page_size;
            self.page_size = page_size;
            self.send(Request::Resize(page_size.0, page_size.1));
        }
        let rails = [Rail::Timeline, Rail::Tabs].map(|rail| {
            let active = self.dial.as_ref().is_some_and(|dial| dial.rail == rail);
            let duration = if !self.pointer_dial || self.reduced_motion {
                0
            } else if active {
                150
            } else {
                125
            };
            let progress =
                Presence::new(
                    match rail {
                        Rail::Timeline => "timeline-reveal",
                        Rail::Tabs => "tabs-reveal",
                    },
                    active,
                )
                .transition(Transition::new(Duration::from_millis(duration)).easing(
                    Easing::cubic_bezier(0.23, 1.0, 0.32, 1.0).expect("valid ease-out curve"),
                ))
                .sample(window, cx)
                .progress;
            if !active
                && progress == 0.0
                && self
                    .exiting_dial
                    .as_ref()
                    .is_some_and(|dial| dial.rail == rail)
            {
                self.exiting_dial = None;
            }
            (rail, active, progress)
        });
        let search = layout.search();
        let panel = rails
            .iter()
            .find(|(rail, _, progress)| *progress > 0.0 && self.len(*rail) > 0 && !self.search_open)
            .map(|(rail, _, progress)| layout.reveal(*rail, *progress));
        let glass = self.glass.sync(window, CHROME, panel);
        let root = div()
            .id("browsem")
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .overflow_hidden()
            .bg(if glass {
                rgba(0x00000000)
            } else {
                rgba(0x181e2cff)
            })
            .on_key_down(cx.listener(Browser::key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |browser, event: &gpui::MouseDownEvent, window, cx| {
                    if browser.search_open
                        && !within(
                            event.position.x.to_f64() as f32,
                            event.position.y.to_f64() as f32,
                            search,
                            0.0,
                        )
                    {
                        browser.dismiss_search(window, cx);
                    }
                }),
            )
            .on_mouse_exit(cx.listener(|browser, _, _, cx| browser.leave_rail(cx)))
            .on_mouse_move(
                cx.listener(move |browser, event: &gpui::MouseMoveEvent, window, cx| {
                    let x = event.position.x.to_f64() as f32;
                    let y = event.position.y.to_f64() as f32;
                    if browser
                        .dial
                        .as_ref()
                        .is_some_and(|dial| layout.contains_rail(dial.rail, x, y))
                    {
                        return;
                    }
                    if !browser.visits.is_empty() && layout.timeline_trigger(x, y) {
                        browser.hover_rail(Rail::Timeline, window, cx);
                    } else if within(x, y, layout.side, 0.0) {
                        browser.hover_rail(Rail::Tabs, window, cx);
                    } else if browser.dial.is_some() || browser.dwell.is_some() {
                        browser.leave_rail(cx);
                    }
                }),
            )
            .on_scroll(
                cx.listener(move |browser, event: &ScrollEvent, window, cx| {
                    let x = event.position.x.to_f64() as f32;
                    let y = event.position.y.to_f64() as f32;
                    if within(x, y, layout.side, 0.0) {
                        browser.hover_rail(Rail::Tabs, window, cx);
                    }
                    // A trackpad can start sending wheel events before mouse movement.
                    // Arm the same dwell timer without skipping the half-second delay.
                    if !browser.visits.is_empty() && layout.timeline_trigger(x, y) {
                        browser.hover_rail(Rail::Timeline, window, cx);
                    }
                    if let Some(rail) = browser.dial.as_ref().map(|dial| dial.rail)
                        && layout.contains_rail(rail, x, y)
                    {
                        browser.move_rail(rail, event, window, cx);
                    }
                }),
            );

        let page = self.page(layout, panel.filter(|_| glass), cx);
        let mut root = root
            .children((!glass).then(|| {
                place(0.0, 0.0, layout.top.width, height).child(
                    img(self.frost.clone())
                        .size_full()
                        .object_fit(ObjectFit::Cover),
                )
            }))
            .child(page)
            .child(place(6.0, height - 30.0, 24.0, 24.0).child(chrome_button(
                "New tab",
                IconName::Plus,
                cx.listener(|browser, _, window, cx| browser.open_tab(window, cx)),
            )));
        if self.search_open {
            root = root.child(
                place(search.x, search.y, search.width, search.height)
                    .rounded(px(search.radius))
                    .bg(rgba(0xffffff14))
                    .id("search-panel")
                    .block_mouse_except_scroll()
                    .flex()
                    .items_center()
                    .px(px(15.0))
                    .gap(px(8.0))
                    .child(glyph(IconName::Search, MUTED))
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.address)
                                .appearance(false)
                                .focus_bordered(false)
                                .small()
                                .aria_label("Search or enter a URL"),
                        ),
                    ),
            );
        }
        let group_status = self.group_status.clone();
        for (rail, active, progress) in rails {
            let visible = self
                .dial
                .as_ref()
                .or(self.exiting_dial.as_ref())
                .filter(|dial| dial.rail == rail);
            if rail == Rail::Timeline && progress < 1.0 && !self.search_open {
                let url = &self.tabs[self.active].url;
                let caption = if url == "about:blank" {
                    "New Tab".into()
                } else {
                    site_label(url)
                };
                root = root
                    .child(
                        place((layout.top.width - 252.0) / 2.0, 5.0, 252.0, 26.0)
                            .opacity(1.0 - progress)
                            .child(
                                center()
                                    .id("open-search")
                                    .role(gpui::Role::Button)
                                    .aria_label("Search or open a website")
                                    .size_full()
                                    .gap(px(6.0))
                                    .rounded(px(7.0))
                                    .cursor_pointer()
                                    .hover(|style| style.bg(rgba(0xffffff12)))
                                    .child(glyph(IconName::Search, MUTED))
                                    .child(
                                        label(caption, 12.0, INK)
                                            .max_w(px(200.0))
                                            .whitespace_nowrap()
                                            .text_ellipsis(),
                                    )
                                    .on_click(cx.listener(|browser, _, window, cx| {
                                        browser.edit(true, window, cx)
                                    })),
                            ),
                    )
                    .child(
                        place(layout.history.x, 0.0, layout.history.width, CHROME)
                            .opacity(1.0 - progress)
                            .child(center().size_full().child(glyph(IconName::Clock, MUTED))),
                    );
            }
            if rail == Rail::Tabs && visible.is_none() {
                root = root.child(self.rail_contents(
                    rail,
                    self.active as f32,
                    self.active,
                    layout.tab_rail,
                    cx,
                ));
                continue;
            }
            let Some((position, index)) = visible
                .filter(|_| progress > 0.0)
                .map(|dial| (dial.position, dial.index(self.len(rail))))
            else {
                continue;
            };
            let area = if rail == Rail::Tabs {
                layout.tab_rail
            } else {
                layout.timeline
            };
            let mut layer = place(0.0, 0.0, layout.top.width, height).child(
                self.rail_contents(rail, position, index, area, cx)
                    .opacity(if rail == Rail::Tabs { 1. } else { progress }),
            );
            if let Some(panel) = panel
                && let Some(preview) = self.preview(rail, index, &layout, glass, cx)
            {
                let full = layout.preview(rail);
                layer = layer.child(
                    place(panel.x, panel.y, panel.width, panel.height)
                        .overflow_hidden()
                        .opacity(progress)
                        .when(active, |el| el.block_mouse_except_scroll())
                        .child(
                            preview
                                .left(px(panel.width - full.width))
                                .top(px(panel.height - full.height)),
                        ),
                );
            }
            if rail == Rail::Tabs
                && active
                && progress == 1.
                && (self.model.is_some() || group_status.is_some())
            {
                let panel = layout.preview(rail);
                layer = layer.child(
                    place(
                        panel.x + 11.0,
                        panel.y + panel.height - 30.0,
                        panel.width - 22.0,
                        20.0,
                    )
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .children(self.model.as_ref().map(|_| {
                        label(
                            if self.grouping {
                                "Grouping…"
                            } else {
                                "Group tabs"
                            },
                            11.0,
                            INK,
                        )
                        .id("group-tabs")
                        .cursor_pointer()
                        .on_click(cx.listener(|browser, _, _, cx| {
                            browser.group_tabs(cx);
                            cx.stop_propagation();
                        }))
                    }))
                    .children(group_status.as_ref().map(|status| {
                        label(status.clone(), 10.0, MUTED)
                            .min_w_0()
                            .whitespace_nowrap()
                            .text_ellipsis()
                    })),
                );
            }
            root = root.child(layer);
        }
        root.children(
            self.error
                .as_ref()
                .filter(|_| self.tabs[self.active].frame.is_some())
                .map(|error| {
                    place(
                        CHROME + 8.0,
                        CHROME + 8.0,
                        (layout.page_width - 16.0).min(560.0),
                        30.0,
                    )
                    .rounded(px(6.0))
                    .bg(rgb(0x3a2633))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .child(
                        label(error.clone(), 11.0, 0xf7ced4)
                            .whitespace_nowrap()
                            .text_ellipsis(),
                    )
                }),
        )
    }
}

fn within(x: f32, y: f32, p: Plate, slack: f32) -> bool {
    x >= p.x - slack
        && x <= p.x + p.width + slack
        && y >= p.y - slack
        && y <= p.y + p.height + slack
}

fn chrome_button(
    id: &'static str,
    icon: IconName,
    click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    center()
        .id(id)
        .w(px(24.0))
        .h(px(24.0))
        .cursor_pointer()
        .rounded(px(6.0))
        .hover(|style| style.bg(rgba(0xe6eeee24)))
        .child(glyph(icon, INK))
        .on_click(click)
}

fn main() {
    gpui::application()
        .with_assets(gpui::assets::AllAssets)
        .run(|cx: &mut App| {
            gpui::init(cx);
            Theme::change(ThemeMode::Dark, None, cx);
            cx.set_reduce_motion(platform::reduce_motion());
            Theme::update(cx, |theme| {
                theme.tokens.background = gpui::transparent_black().into()
            });
            let bounds = Bounds::centered(None, size(px(1200.0), px(785.0)), cx);
            let mut options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(690.0), px(480.0))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Browsem".into()),
                    appears_transparent: cfg!(target_os = "macos"),
                    traffic_light_position: Some(point(px(13.0), px(11.0))),
                }),
                ..Default::default()
            };
            if cfg!(target_os = "macos") {
                options.window_background = WindowBackgroundAppearance::Transparent;
            }
            cx.open_window(options, |window, cx| {
                let browser = cx.new(|cx| Browser::new(window, cx));
                cx.new(|cx| Root::new(browser, window, cx))
            })
            .expect("could not open Browsem");
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            cx.activate(true);
        });
}

#[cfg(test)]
mod layout_tests {
    use super::*;

    #[test]
    fn timeline_leaves_inline_search_accessible() {
        let layout = Layout::new(1000., 700.);
        assert!(layout.timeline_trigger(210., 18.));
        assert!(layout.timeline_trigger(500., 2.));
        assert!(!layout.timeline_trigger(500., 18.));
        assert!(layout.search().y + layout.search().height <= CHROME);
    }

    #[test]
    fn previews_grow_from_their_rail_without_moving_the_page() {
        let layout = Layout::new(1000., 700.);
        for rail in [Rail::Timeline, Rail::Tabs] {
            let full = layout.preview(rail);
            let halfway = layout.reveal(rail, 0.5);
            assert_eq!((full.x, full.y), (halfway.x, halfway.y));
            assert_eq!(
                halfway.width * halfway.height,
                full.width * full.height / 2.
            );
            assert_eq!(full, layout.reveal(rail, 1.));
        }
    }

    #[test]
    fn tab_strip_scroll_area_reaches_outside_the_popover() {
        let layout = Layout::new(1000.0, 700.0);
        let preview = layout.preview(Rail::Tabs);
        assert!(layout.contains_rail(Rail::Tabs, CHROME / 2.0, CHROME + 8.0));
        assert!(layout.contains_rail(Rail::Tabs, CHROME / 2.0, preview.y + preview.height / 2.0));
        assert!(layout.contains_rail(Rail::Tabs, preview.x + 12.0, preview.y + 12.0));
        assert!(!layout.contains_rail(Rail::Tabs, CHROME + 30.0, CHROME + 8.0));
        assert!(!layout.contains_rail(Rail::Tabs, CHROME / 2.0, 685.0));
        assert_eq!(preview.x, layout.side.width);
    }
    #[test]
    fn shared_glass_surfaces_use_equal_edges_and_leave_page_coordinates_intact() {
        let layout = Layout::new(1000.0, 700.0);
        assert_eq!(layout.top.height, layout.side.width);
        for panel in [layout.preview(Rail::Tabs), layout.preview(Rail::Timeline)] {
            let regions = page_regions(layout.page_width, layout.page_height, Some(panel));
            let remaining: f32 = regions.iter().map(|pane| pane.width * pane.height).sum();
            assert_eq!(
                remaining + panel.width * panel.height,
                layout.page_width * layout.page_height
            );
            for pane in regions {
                assert!(!within(
                    panel.x + panel.width / 2.0 - CHROME,
                    panel.y + panel.height / 2.0 - CHROME,
                    pane,
                    0.0
                ));
            }
        }
    }
}
