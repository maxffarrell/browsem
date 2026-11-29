mod engine;
mod grouping;
mod material;
mod platform;
mod rail;
mod store;

use engine::{Event, Request, TabId};
use gpui::{
    Animation, AnimationExt, AnyElement, App, Bounds, ClickEvent, Context, Div, Entity,
    FocusHandle, Focusable, KeyDownEvent, MouseButton, ObjectFit, Point, RenderImage, ScrollEvent,
    TitlebarOptions, Window, WindowBackgroundAppearance, WindowBounds, WindowOptions, div, img,
    point, prelude::*, px, rgb, rgba, size,
};
use gpui_kit as gpui;
use gpui_kit::assets::IconName;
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
const MUTED: u32 = 0xaab1b5;
const PAGE_X: f32 = 40.0;
const PAGE_Y: f32 = 43.0;
const MARGIN: f32 = 6.0;
const TOP_HEIGHT: f32 = 34.0;
const BOTTOM_HEIGHT: f32 = 26.0;
const SIDE_WIDTH: f32 = 29.0;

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
    icons: HashMap<String, Icon>,
    glass: platform::Glass,
    frost: Arc<RenderImage>,
    focus: FocusHandle,
    address: Entity<InputState>,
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
    animate_tab_popover: bool,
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
            frost: material::frosted(None),
            focus,
            address,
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
            animate_tab_popover: false,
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
                    self.icons.insert(key, material::icon(&image));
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
        self.address.update(cx, |input, cx| {
            input.focus(window, cx);
            if select {
                input.select_all(window, cx);
            }
        });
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
        self.animate_tab_popover = false;
    }

    fn hover_rail(&mut self, rail: Rail, window: &mut Window, cx: &mut Context<Self>) {
        if self.dial.as_ref().is_some_and(|dial| dial.rail == rail)
            || self.dwell.is_some_and(|(pending, _)| pending == rail)
        {
            return;
        }
        self.close_dial();
        if rail == Rail::Tabs {
            self.dial = Some(Dial::new(rail, self.active));
            self.animate_tab_popover = !self.reduced_motion;
            cx.notify();
            return;
        }
        self.dwell_id += 1;
        let token = self.dwell_id;
        self.dwell = Some((rail, token));
        cx.spawn_in(window, async move |view, cx| {
            cx.background_executor().timer(rail::DWELL).await;
            let _ = view.update_in(cx, |browser, window, cx| {
                if browser.dwell == Some((rail, token)) && window.is_window_active() {
                    browser.dwell = None;
                    let index = browser.tabs[browser.active]
                        .visit
                        .and_then(|id| browser.visits.iter().position(|visit| visit.id == id))
                        .unwrap_or_else(|| browser.visits.len().saturating_sub(1));
                    browser.dial = Some(Dial::new(rail, index));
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

    fn select(&mut self, rail: Rail, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ready {
            return;
        }
        match rail {
            Rail::Timeline => {
                let Some(visit) = self.visits.get(index) else {
                    return;
                };
                let url = visit.url.clone();
                self.navigate(url, window, cx);
            }
            Rail::Tabs => {
                let Some(tab) = self.tabs.get(index) else {
                    return;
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
        if in_address {
            if key.key == "escape" {
                let address = display_address(&self.tabs[self.active].url);
                self.set_address(address, window, cx);
                self.focus.focus(window, cx);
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
    expanded_side: Plate,
    bottom: Plate,
    page_width: f32,
    page_height: f32,
}

impl Layout {
    fn new(width: f32, height: f32) -> Self {
        let top = plate(MARGIN, 4.0, width - 2.0 * MARGIN, TOP_HEIGHT, 9.0);
        let bottom = plate(
            MARGIN,
            height - BOTTOM_HEIGHT - 4.0,
            top.width,
            BOTTOM_HEIGHT,
            8.0,
        );
        let side = plate(MARGIN, PAGE_Y, SIDE_WIDTH, bottom.y - PAGE_Y - 5.0, 8.0);
        let popover_height = side.height.min(360.0);
        let expanded_side = plate(
            8.0,
            side.y + (side.height - popover_height) / 2.0,
            174.0,
            popover_height,
            14.0,
        );
        let leading = if cfg!(target_os = "macos") {
            79.0
        } else {
            12.0
        };
        let timeline = plate(leading, top.y, width - leading - MARGIN, TOP_HEIGHT, 9.0);
        let history = plate(width - 96.0, top.y, 82.0, top.height, 7.0);
        Self {
            top,
            timeline,
            history,
            side,
            expanded_side,
            bottom,
            page_width: width - PAGE_X - MARGIN,
            page_height: side.height,
        }
    }

    fn preview(&self, rail: Rail) -> Plate {
        match rail {
            Rail::Timeline => plate(
                self.timeline.x + self.timeline.width / 2.0 - 154.0,
                self.top.y + self.top.height + 7.0,
                308.0,
                206.0,
                13.0,
            ),
            Rail::Tabs => plate(
                self.expanded_side.x + self.expanded_side.width + 6.0,
                self.expanded_side.y + self.expanded_side.height / 2.0 - 95.0,
                276.0,
                190.0,
                13.0,
            ),
        }
    }

    fn contains_rail(&self, rail: Rail, x: f32, y: f32) -> bool {
        let within_preview = within(x, y, self.preview(rail), 6.0);
        match rail {
            Rail::Timeline => within(x, y, self.timeline, 3.0) || within_preview,
            Rail::Tabs => {
                within(x, y, self.side, 3.0)
                    || within(x, y, self.expanded_side, 4.0)
                    || within_preview
            }
        }
    }
}

fn glyph(name: IconName, color: u32) -> KitIcon {
    KitIcon::new(name)
        .with_size(px(14.0))
        .text_color(rgb(color))
}

impl Browser {
    fn surface(&self, p: Plate, glass: bool) -> Div {
        let element = place(p.x, p.y, p.width, p.height)
            .rounded(px(p.radius))
            .border_1()
            .border_color(rgba(0xe6eeee22));
        if glass {
            element.bg(rgba(0x11151829))
        } else {
            element.overflow_hidden().bg(rgb(0x172531)).child(
                img(self.frost.clone())
                    .absolute()
                    .size_full()
                    .rounded(px(p.radius))
                    .object_fit(ObjectFit::Cover),
            )
        }
    }

    fn icon(&mut self, url: &str, blur: usize) -> Arc<RenderImage> {
        let key = site_key(url);
        self.icons.entry(key.clone()).or_insert_with(|| {
            self.store
                .icon(&key)
                .map(|pixels| material::icon(&pixels))
                .unwrap_or_else(|| material::default_icon(&key))
        })[blur.min(3)]
        .clone()
    }

    fn rail_item(&self, rail: Rail, index: usize) -> (&str, &str) {
        match rail {
            Rail::Timeline => (&self.visits[index].title, &self.visits[index].url),
            Rail::Tabs => (&self.tabs[index].title, &self.tabs[index].url),
        }
    }

    fn rail_surface(&mut self, rail: Rail, p: Plate, glass: bool, cx: &mut Context<Self>) -> Div {
        let len = self.len(rail);
        let current = self
            .dial
            .as_ref()
            .filter(|dial| dial.rail == rail && (rail == Rail::Timeline || p.width > SIDE_WIDTH))
            .map(|dial| (dial.position, dial.index(len)));
        let surface = self.surface(
            Plate {
                x: 0.0,
                y: 0.0,
                ..p
            },
            glass,
        );
        let mut contents = place(p.x, p.y, p.width, p.height).child(surface);
        let Some((position, selected)) = current else {
            let closed = center()
                .size_full()
                .flex_col()
                .gap(px(4.0))
                .child(glyph(IconName::PanelLeft, INK))
                .child(label(self.tabs.len().to_string(), 10.0, MUTED));
            contents = contents.child(closed);
            return self.rail_target(contents, rail, cx);
        };
        if len == 0 {
            contents = contents.child(center().size_full().child(label(
                "No visits yet",
                12.0,
                MUTED,
            )));
            return self.rail_target(contents, rail, cx);
        }
        let (title, _) = self.rail_item(rail, selected);
        let title = title.to_owned();
        let horizontal = rail == Rail::Timeline;
        let center_x = p.width / 2.0;
        let center_y = p.height / 2.0;
        let radius = if horizontal {
            ((center_x - 115.0) / 40.0).floor().max(1.0) as usize
        } else {
            (center_y / 48.0).floor() as usize
        };
        let start = selected.saturating_sub(radius + 1);
        let end = (selected + radius + 2).min(len);
        for index in start..end {
            if index == selected {
                continue;
            }
            let offset = index as f32 - position;
            let distance = offset.abs();
            let blur = ((distance + 0.15) / 1.35).floor() as usize;
            let alpha = (1.04 - distance * 0.15).clamp(0.18, 0.93);
            let (_, url) = self.rail_item(rail, index);
            let url = url.to_owned();
            let icon = self.icon(&url, blur);
            let (x, y) = if horizontal {
                (
                    center_x + offset.signum() * 76.0 + offset * 32.0 - 13.0,
                    center_y - 13.0,
                )
            } else {
                (center_x - 13.0, center_y + offset * 38.0 - 13.0)
            };
            if x < 0.0 || x + 26.0 > p.width || y < 2.0 || y + 26.0 > p.height - 2.0 {
                continue;
            }
            contents = contents.child(
                place(x, y, 26.0, 26.0)
                    .id(("rail-item", index))
                    .cursor_pointer()
                    .child(img(icon).size_full().opacity(alpha))
                    .on_click(cx.listener(move |browser, _, window, cx| {
                        browser.select(rail, index, window, cx);
                        cx.stop_propagation();
                    })),
            );
        }
        let (_, url) = self.rail_item(rail, selected);
        let url = url.to_owned();
        let current_icon = self.icon(&url, 0);
        let (x, width) = if horizontal {
            (center_x - 92.0, 184.0)
        } else {
            (9.0, p.width - 18.0)
        };
        contents = contents.child(
            place(x, center_y - 13.0, width, 26.0)
                .id(("rail-center", rail as usize))
                .cursor_pointer()
                .flex()
                .items_center()
                .gap(px(5.0))
                .px(px(5.0))
                .rounded(px(7.0))
                .bg(rgba(0x65787c33))
                .child(img(current_icon).size(px(23.0)).flex_shrink_0())
                .child(
                    label(title, 12.0, INK)
                        .min_w_0()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .pr(px(5.0)),
                )
                .on_click(cx.listener(move |browser, _, window, cx| {
                    browser.select(rail, selected, window, cx);
                    cx.stop_propagation();
                })),
        );
        self.rail_target(contents, rail, cx)
    }

    fn rail_target(&self, contents: Div, rail: Rail, cx: &mut Context<Self>) -> Div {
        contents
            .on_mouse_move(
                cx.listener(move |browser, _, window, cx| browser.hover_rail(rail, window, cx)),
            )
            .on_scroll(cx.listener(move |browser, event, window, cx| {
                browser.move_rail(rail, event, window, cx)
            }))
    }

    fn preview(
        &mut self,
        rail: Rail,
        layout: &Layout,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let len = self.len(rail);
        if len == 0 {
            return None;
        }
        let index = self.dial.as_ref()?.index(len);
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
            .h(px(h - 56.0))
            .w_full()
            .overflow_hidden()
            .rounded(px(9.0))
            .bg(rgb(0x1c2c3a));
        if let Some(image) = image {
            thumbnail = thumbnail.child(img(image).size_full().object_fit(ObjectFit::Cover));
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
                    13.0,
                    MUTED,
                ));
        }
        Some(
            place(x, y, w, h)
                .id("website-preview")
                .on_click(cx.listener(move |browser, _, window, cx| {
                    browser.select(rail, index, window, cx);
                    cx.stop_propagation();
                }))
                .on_scroll(cx.listener(move |browser, event, window, cx| {
                    browser.move_rail(rail, event, window, cx)
                }))
                .rounded(px(radius))
                .bg(rgb(0x202629))
                .shadow_lg()
                .border_1()
                .border_color(rgba(0xe6eeee29))
                .p(px(7.0))
                .child(thumbnail)
                .child(
                    div()
                        .px(px(5.0))
                        .pt(px(5.0))
                        .overflow_hidden()
                        .child(label(title, 12.0, INK).whitespace_nowrap().text_ellipsis())
                        .child(
                            label(subtitle, 10.0, MUTED)
                                .whitespace_nowrap()
                                .text_ellipsis(),
                        ),
                )
                .into_any_element(),
        )
    }

    fn page(&mut self, width: f32, height: f32, cx: &mut Context<Self>) -> AnyElement {
        let active = &self.tabs[self.active];
        let page = place(PAGE_X, PAGE_Y, width, height)
            .id("web-content")
            .rounded(px(8.0))
            .overflow_hidden();
        let Some(frame) = active.frame.clone() else {
            return page
                .bg(rgb(0x171a1d))
                .child(self.start_page(cx))
                .into_any_element();
        };
        let page = page
            .bg(rgb(0xf8fafb))
            .child(img(frame).size_full().object_fit(ObjectFit::Fill))
            .on_click(cx.listener(move |browser, event: &ClickEvent, window, cx| {
                if browser.dial.is_some() {
                    return;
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
            "Enter a site or search to begin.".into()
        };
        let key = if cfg!(target_os = "macos") {
            "⌘L"
        } else {
            "Ctrl+L"
        };
        center()
            .size_full()
            .flex_col()
            .gap(px(10.0))
            .child(
                label(if blank { "Browsem" } else { &tab.title }, 32.0, INK)
                    .font_weight(gpui::FontWeight::MEDIUM),
            )
            .child(label(status, 13.0, MUTED).max_w(px(430.0)).text_center())
            .when(blank && self.ready, |view| {
                view.child(
                    center()
                        .id("start-browsing")
                        .cursor_pointer()
                        .mt(px(9.0))
                        .gap(px(13.0))
                        .px(px(11.0))
                        .h(px(29.0))
                        .rounded(px(6.0))
                        .bg(rgb(0x242b2e))
                        .hover(|style| style.bg(rgb(0x30393c)))
                        .child(label("Open address field", 11.0, INK))
                        .child(label(key, 10.0, MUTED))
                        .on_click(
                            cx.listener(|browser, _, window, cx| browser.edit(true, window, cx)),
                        ),
                )
            })
    }
}

fn web_point(point: Point<gpui::Pixels>, width: f32, height: f32, size: (u32, u32)) -> (i32, i32) {
    let x = ((point.x.to_f64() as f32 - PAGE_X) / width * size.0 as f32)
        .clamp(0.0, size.0.saturating_sub(1) as f32);
    let y = ((point.y.to_f64() as f32 - PAGE_Y) / height * size.1 as f32)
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
        let glass = self
            .glass
            .sync(window, [layout.top, layout.side, layout.bottom]);
        let rail = self.dial.as_ref().map(|dial| dial.rail);
        let root = div()
            .id("browsem")
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .overflow_hidden()
            .bg(if glass {
                rgba(0x141719ae)
            } else {
                rgba(0x15191bff)
            })
            .on_key_down(cx.listener(Browser::key))
            .on_mouse_exit(cx.listener(|browser, _, _, cx| {
                browser.close_dial();
                cx.notify();
            }))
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
                    if within(x, y, layout.history, 4.0) || (y <= 7.0 && x > layout.timeline.x) {
                        browser.hover_rail(Rail::Timeline, window, cx);
                    } else if within(x, y, layout.side, 2.0) {
                        browser.hover_rail(Rail::Tabs, window, cx);
                    } else if browser.dial.is_some() || browser.dwell.is_some() {
                        browser.close_dial();
                        cx.notify();
                    }
                }),
            )
            .on_scroll(
                cx.listener(move |browser, event: &ScrollEvent, window, cx| {
                    let Some(rail) = browser.dial.as_ref().map(|dial| dial.rail) else {
                        return;
                    };
                    if layout.contains_rail(
                        rail,
                        event.position.x.to_f64() as f32,
                        event.position.y.to_f64() as f32,
                    ) {
                        browser.move_rail(rail, event, window, cx);
                    }
                }),
            );

        let left = layout.timeline.x + 3.0;
        let nav = place(left, layout.top.y, 77.0, layout.top.height)
            .flex()
            .items_center()
            .gap(px(2.0))
            .child(chrome_button(
                "Back",
                IconName::ChevronLeft,
                cx.listener(|browser, _, _, _| browser.send(Request::Back)),
            ))
            .child(chrome_button(
                "Forward",
                IconName::ChevronRight,
                cx.listener(|browser, _, _, _| browser.send(Request::Forward)),
            ))
            .child(chrome_button(
                "Reload",
                IconName::RotateCw,
                cx.listener(|browser, _, _, _| browser.send(Request::Reload)),
            ));
        let group_width = if self.model.is_some() { 82.0 } else { 0.0 };
        let address_width = (layout.history.x - left - 95.0 - group_width).min(510.0);
        let address_x = ((width - address_width) / 2.0).max(left + 81.0);
        let address = place(address_x, layout.top.y + 5.0, address_width, 24.0)
            .flex()
            .items_center()
            .rounded(px(6.0))
            .px(px(2.0))
            .bg(rgba(0x03060948))
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&self.address)
                        .appearance(false)
                        .focus_bordered(false)
                        .small()
                        .aria_label("Address and search"),
                ),
            );
        let history = place(
            layout.history.x,
            layout.history.y,
            layout.history.width,
            layout.history.height,
        )
        .child(
            center()
                .size_full()
                .gap(px(6.0))
                .child(glyph(IconName::Clock, MUTED))
                .child(label("Timeline", 11.0, INK)),
        );
        let group = self.model.as_ref().map(|_| {
            place(
                layout.history.x - group_width,
                layout.top.y + 5.0,
                group_width - 5.0,
                24.0,
            )
            .id("group-tabs")
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.0))
            .cursor_pointer()
            .hover(|style| style.bg(rgba(0xd8eeef20)))
            .child(label(
                if self.grouping {
                    "Grouping…"
                } else {
                    "Group tabs"
                },
                11.0,
                INK,
            ))
            .on_click(cx.listener(|browser, _, _, cx| browser.group_tabs(cx)))
        });
        let page = self.page(layout.page_width, layout.page_height, cx);
        let side = self.rail_surface(Rail::Tabs, layout.side, glass, cx);
        let mut root = root
            .child(page)
            .child(self.surface(layout.top, glass))
            .child(self.surface(layout.bottom, glass))
            .child(side);
        if rail == Some(Rail::Timeline) {
            root = root.child(self.rail_surface(Rail::Timeline, layout.timeline, glass, cx));
        } else {
            root = root
                .child(nav)
                .child(address)
                .child(history)
                .children(group);
        }
        if rail == Some(Rail::Tabs) {
            let expanded = self
                .rail_surface(Rail::Tabs, layout.expanded_side, false, cx)
                .rounded(px(layout.expanded_side.radius))
                .shadow_lg()
                .block_mouse_except_scroll();
            if self.animate_tab_popover {
                let x = layout.expanded_side.x;
                root = root.child(expanded.with_animation(
                    "tabs-popover",
                    Animation::new(Duration::from_millis(125)).with_easing(gpui::ease_out_quint()),
                    move |view, progress| view.left(px(x - 6.0 + 6.0 * progress)).opacity(progress),
                ));
            } else {
                root = root.child(expanded);
            }
        }
        root.child(
            place(8.0, layout.bottom.y + 1.0, 25.0, 24.0).child(chrome_button(
                "New tab",
                IconName::Plus,
                cx.listener(|browser, _, window, cx| browser.open_tab(window, cx)),
            )),
        )
        .children(rail.and_then(|rail| self.preview(rail, &layout, cx)))
        .children(self.group_status.as_ref().map(|status| {
            place(47.0, layout.bottom.y, width - 59.0, layout.bottom.height)
                .flex()
                .items_center()
                .justify_end()
                .pr(px(8.0))
                .child(
                    label(status.clone(), 11.0, MUTED)
                        .whitespace_nowrap()
                        .text_ellipsis(),
                )
        }))
        .children(
            self.error
                .as_ref()
                .filter(|_| self.tabs[self.active].frame.is_some())
                .map(|error| {
                    place(
                        PAGE_X + 8.0,
                        PAGE_Y + 8.0,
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
