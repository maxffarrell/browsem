use anyhow::{Context, Result, bail};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use image::RgbaImage;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    env,
    io::{BufRead, BufReader},
    net::{Ipv4Addr, TcpStream},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};
use url::Url;

pub type TabId = u64;

pub enum Request {
    Select(TabId),
    Open(TabId, String),
    Navigate(String),
    Resize(u32, u32),
    Back,
    Forward,
    Reload,
    Pointer { x: i32, y: i32, button: u8 },
    Wheel { x: i32, y: i32, dx: i32, dy: i32 },
    Key(String),
    Shutdown,
}

#[derive(Debug)]
pub enum Event {
    Ready,
    TabOpened(TabId),
    Error(String),
    Page {
        id: TabId,
        url: String,
        title: String,
        new_visit: bool,
    },
    Frame {
        id: TabId,
        url: String,
        complete: bool,
        image: Arc<RgbaImage>,
    },
    Icon {
        url: String,
        image: RgbaImage,
    },
}

pub struct Worker {
    pub requests: mpsc::Sender<Request>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.requests.send(Request::Shutdown);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

pub fn spawn() -> (Worker, mpsc::Receiver<Event>) {
    let (requests, input) = mpsc::channel();
    let (output, events) = mpsc::channel();
    let thread = thread::spawn(move || {
        if let Err(error) = run(&input, &output) {
            let _ = output.send(Event::Error(format!("{error:#}")));
        }
    });
    (
        Worker {
            requests,
            thread: Some(thread),
        },
        events,
    )
}

fn driver_path() -> PathBuf {
    if let Some(path) = env::var_os("BROWSEM_WEBDRIVER") {
        return path.into();
    }
    if cfg!(target_os = "macos") {
        let bundle = PathBuf::from("/Applications/Ladybird.app/Contents/MacOS");
        for name in ["ladybird-driver", "WebDriver"] {
            let installed = bundle.join(name);
            if installed.is_file() {
                return installed;
            }
        }
    }
    PathBuf::from(if cfg!(windows) {
        "WebDriver.exe"
    } else {
        "WebDriver"
    })
}

struct Driver {
    process: Child,
    origin: String,
    session: String,
    http: ureq::Agent,
    navigations: mpsc::Receiver<Navigation>,
}

impl Driver {
    fn start() -> Result<Self> {
        let path = driver_path();
        let process = Command::new(&path)
            .args(["--headless", "--listen-address", "127.0.0.1", "--port", "0"])
            .stdout(Stdio::piped())
            .spawn()
            .with_context(|| {
                format!(
                    "Could not launch {}. Set BROWSEM_WEBDRIVER to a Ladybird WebDriver executable",
                    path.display()
                )
            })?;
        let config = ureq::Agent::config_builder()
            .proxy(None)
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(12)))
            .build();
        let mut driver = Self {
            process,
            origin: String::new(),
            session: String::new(),
            http: config.into(),
            navigations: mpsc::channel().1,
        };
        let stdout = driver
            .process
            .stdout
            .take()
            .context("Missing WebDriver stdout")?;
        let (send, receive) = mpsc::sync_channel(1);
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Some(port) = line.strip_prefix("Listening on 127.0.0.1:") {
                    let _ = send.try_send(port.trim().parse::<u16>());
                }
            }
        });
        let port = receive
            .recv_timeout(Duration::from_secs(5))
            .context("Ladybird WebDriver did not start listening")??;
        driver.origin = format!("http://127.0.0.1:{port}");
        let result = driver.call("POST", "/session", json!({
            "capabilities": {"alwaysMatch": {"pageLoadStrategy": "none", "unhandledPromptBehavior": "dismiss", "webSocketUrl": true}}
        }))?;
        driver.session = result["sessionId"]
            .as_str()
            .context("Missing Ladybird session")?
            .to_owned();
        let endpoint = result["capabilities"]["webSocketUrl"]
            .as_str()
            .context("Ladybird did not return its navigation endpoint")?;
        driver.navigations = subscribe(endpoint)?;
        Ok(driver)
    }

    fn call(&self, method: &str, path: &str, body: Value) -> Result<Value> {
        let url = format!("{}{path}", self.origin);
        let response = (match method {
            "POST" => self
                .http
                .post(&url)
                .header("Connection", "close")
                .send_json(body),
            "DELETE" => self.http.delete(&url).header("Connection", "close").call(),
            _ => self.http.get(&url).header("Connection", "close").call(),
        })
        .with_context(|| format!("Ladybird {method} {path}"))?;
        let status = response.status();
        let value = response
            .into_body()
            .read_json::<Value>()
            .with_context(|| format!("Read Ladybird {method} {path}"))?["value"]
            .clone();
        if !status.is_success() {
            bail!(
                "{}",
                value["message"]
                    .as_str()
                    .unwrap_or("Ladybird rejected the request")
            );
        }
        Ok(value)
    }

    fn get(&self, path: &str) -> Result<Value> {
        self.call(
            "GET",
            &format!("/session/{}{path}", self.session),
            Value::Null,
        )
    }

    fn post(&self, path: &str, value: Value) -> Result<Value> {
        self.call("POST", &format!("/session/{}{path}", self.session), value)
    }

    fn actions(&self, kind: &str, actions: Value) -> Result<Value> {
        self.post(
            "/actions",
            json!({"actions":[{
                "type":kind,"id":kind,"parameters":{"pointerType":"mouse"},"actions":actions
            }]}),
        )
    }
}

impl Drop for Driver {
    fn drop(&mut self) {
        if !self.session.is_empty() {
            let _ = self.call("DELETE", &format!("/session/{}", self.session), Value::Null);
        }
        // Ladybird handles SIGTERM to discard its temporary WebDriver profile.
        #[cfg(unix)]
        let _ = Command::new("/bin/kill")
            .args(["-TERM", &self.process.id().to_string()])
            .status();
        #[cfg(not(unix))]
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

struct Navigation {
    context: String,
    url: String,
    same_document: bool,
}

fn subscribe(endpoint: &str) -> Result<mpsc::Receiver<Navigation>> {
    let endpoint = Url::parse(endpoint)?;
    if endpoint.scheme() != "ws" || endpoint.host_str() != Some("127.0.0.1") {
        bail!("Ladybird did not return a loopback navigation endpoint");
    }
    let port = endpoint
        .port_or_known_default()
        .context("Missing navigation port")?;
    let stream =
        TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), Duration::from_secs(3))?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let (mut socket, _) = tungstenite::client(endpoint.as_str(), stream).map_err(|error| {
        anyhow::anyhow!("Could not connect to Ladybird navigation events: {error}")
    })?;
    let subscribe = json!({
        "id":1, "method":"session.subscribe",
        "params":{"events":[
            "browsingContext.navigationCommitted",
            "browsingContext.fragmentNavigated",
            "browsingContext.historyUpdated"
        ]}
    });
    socket.send(tungstenite::Message::Text(subscribe.to_string().into()))?;
    let response: Value = serde_json::from_str(socket.read()?.to_text()?)?;
    if response["type"] != "success" {
        bail!("Ladybird could not subscribe to navigation events: {response}");
    }
    socket.get_mut().set_read_timeout(None)?;
    let (send, receive) = mpsc::channel();
    thread::spawn(move || {
        while let Ok(message) = socket.read() {
            let Ok(text) = message.into_text() else {
                continue;
            };
            let Ok(value) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            let Some(context) = value["params"]["context"].as_str() else {
                continue;
            };
            let Some(url) = value["params"]["url"].as_str() else {
                continue;
            };
            let same_document = value["method"] != "browsingContext.navigationCommitted";
            if send
                .send(Navigation {
                    context: context.into(),
                    url: url.into(),
                    same_document,
                })
                .is_err()
            {
                break;
            }
        }
    });
    Ok(receive)
}

struct Page {
    handle: String,
    url: String,
    title: String,
    frame: String,
    size: (u32, u32),
    fetched_icon: Option<String>,
    complete: bool,
}

impl Page {
    fn new(handle: String) -> Self {
        Self {
            handle,
            url: String::new(),
            title: String::new(),
            frame: String::new(),
            size: (0, 0),
            fetched_icon: None,
            complete: false,
        }
    }
}

fn run(input: &mpsc::Receiver<Request>, output: &mpsc::Sender<Event>) -> Result<()> {
    let driver = Driver::start()?;
    let initial = driver
        .get("/window")?
        .as_str()
        .context("Missing initial tab")?
        .to_owned();
    let mut tabs = HashMap::from([(0, Page::new(initial))]);
    let mut active = 0;
    let mut size = (1040, 620);
    let mut next_frame = Instant::now();
    let mut wheel = None;
    let mut next_external_tab = TabId::MAX;
    output.send(Event::Ready)?;
    loop {
        let incoming = input.recv_timeout(next_frame.saturating_duration_since(Instant::now()));
        match incoming {
            Err(mpsc::RecvTimeoutError::Disconnected) | Ok(Request::Shutdown) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Ok(Request::Wheel { x, y, dx, dy }) => {
                let (_, _, old_x, old_y) = wheel.unwrap_or((x, y, 0i32, 0i32));
                wheel = Some((x, y, old_x.saturating_add(dx), old_y.saturating_add(dy)));
            }
            Ok(command) => {
                flush_wheel(&driver, &mut wheel);
                if let Err(error) = perform(&driver, &mut tabs, &mut active, &mut size, command) {
                    output.send(Event::Error(format!("{error:#}")))?;
                }
            }
        }
        drain_navigations(&driver, &mut tabs, &mut next_external_tab, output)?;
        if Instant::now() < next_frame {
            continue;
        }
        flush_wheel(&driver, &mut wheel);
        let result = poll(&driver, active, &mut tabs, &mut next_external_tab, output);
        next_frame = Instant::now()
            + if result.is_ok() {
                Duration::from_millis(85)
            } else {
                Duration::from_secs(1)
            };
        if let Err(error) = result {
            output.send(Event::Error(format!("Could not read Ladybird: {error:#}")))?;
        }
    }
    Ok(())
}

fn flush_wheel(driver: &Driver, wheel: &mut Option<(i32, i32, i32, i32)>) {
    if let Some((x, y, dx, dy)) = wheel.take() {
        let result = driver.actions(
            "wheel",
            json!([
                {"type":"scroll","x":x,"y":y,"deltaX":dx,"deltaY":dy,"duration":0}
            ]),
        );
        if result.is_err() {
            let _ = driver.post(
                "/execute/sync",
                json!({
                    "script":"window.scrollBy(arguments[0],arguments[1]);", "args":[dx,dy]
                }),
            );
        }
    }
}

fn perform(
    driver: &Driver,
    tabs: &mut HashMap<TabId, Page>,
    active: &mut TabId,
    size: &mut (u32, u32),
    command: Request,
) -> Result<()> {
    let path = match command {
        Request::Open(id, url) => {
            let result = driver.post("/window/new", json!({"type":"tab"}))?;
            let handle = result["handle"]
                .as_str()
                .context("Missing new tab handle")?;
            tabs.insert(id, Page::new(handle.to_owned()));
            select(driver, tabs, active, id, *size)?;
            if url != "about:blank" {
                driver.post("/url", json!({"url":url}))?;
            }
            return Ok(());
        }
        Request::Select(id) => return select(driver, tabs, active, id, *size),
        Request::Resize(width, height) => {
            *size = (width, height);
            return set_size(driver, tabs.get_mut(active).unwrap(), *size);
        }
        Request::Navigate(url) => {
            driver.post("/url", json!({"url":url}))?;
            return Ok(());
        }
        Request::Back => "/back",
        Request::Forward => "/forward",
        Request::Reload => "/refresh",
        Request::Pointer { x, y, button } => {
            driver.actions(
                "pointer",
                json!([
                    {"type":"pointerMove","origin":"viewport","x":x,"y":y,"duration":0},
                    {"type":"pointerDown","button":button},{"type":"pointerUp","button":button}
                ]),
            )?;
            return Ok(());
        }
        Request::Key(key) => {
            let actions: Vec<_> = key
                .chars()
                .flat_map(|key| {
                    [
                        json!({"type":"keyDown","value":key.to_string()}),
                        json!({"type":"keyUp","value":key.to_string()}),
                    ]
                })
                .collect();
            driver.actions("key", Value::Array(actions))?;
            return Ok(());
        }
        Request::Wheel { .. } | Request::Shutdown => unreachable!("wheel input is coalesced"),
    };
    driver.post(path, json!({}))?;
    Ok(())
}

fn select(
    driver: &Driver,
    tabs: &mut HashMap<TabId, Page>,
    active: &mut TabId,
    id: TabId,
    size: (u32, u32),
) -> Result<()> {
    let page = tabs
        .get_mut(&id)
        .context("This tab is unavailable in Ladybird")?;
    driver.post("/window", json!({"handle":page.handle}))?;
    *active = id;
    set_size(driver, page, size)
}

fn set_size(driver: &Driver, page: &mut Page, size: (u32, u32)) -> Result<()> {
    if size != page.size {
        driver.post("/window/rect", json!({"width":size.0,"height":size.1}))?;
        page.size = size;
    }
    Ok(())
}

fn drain_navigations(
    driver: &Driver,
    tabs: &mut HashMap<TabId, Page>,
    next_external_tab: &mut TabId,
    output: &mpsc::Sender<Event>,
) -> Result<()> {
    while let Ok(event) = driver.navigations.try_recv() {
        let tab = tabs
            .iter()
            .find(|(_, page)| page.handle == event.context)
            .map(|(id, _)| *id);
        let id = if let Some(tab) = tab {
            tab
        } else {
            let handles = driver.get("/window/handles")?;
            if !handles
                .as_array()
                .is_some_and(|handles| handles.iter().any(|handle| *handle == event.context))
            {
                continue;
            }
            let id = *next_external_tab;
            *next_external_tab -= 1;
            tabs.insert(id, Page::new(event.context));
            output.send(Event::TabOpened(id))?;
            id
        };
        let page = tabs.get_mut(&id).unwrap();
        // A history-state event can follow a fragment event for the same entry.
        if event.same_document && page.url == event.url {
            continue;
        }
        page.url = event.url;
        page.title.clear();
        page.frame.clear();
        page.fetched_icon = None;
        page.complete = false;
        output.send(Event::Page {
            id,
            url: page.url.clone(),
            title: String::new(),
            new_visit: true,
        })?;
    }
    Ok(())
}

fn poll(
    driver: &Driver,
    id: TabId,
    tabs: &mut HashMap<TabId, Page>,
    next_external_tab: &mut TabId,
    output: &mpsc::Sender<Event>,
) -> Result<()> {
    let state = driver.post("/execute/sync", json!({
        "script":"return [location.href, document.title, document.querySelector('link[rel~=icon]')?.href ?? null, document.readyState];",
        "args":[]
    }))?;
    drain_navigations(driver, tabs, next_external_tab, output)?;
    let page = tabs.get_mut(&id).expect("the active tab has a handle");
    let url = state[0].as_str().context("Missing page URL")?;
    if !page.url.is_empty() && page.url != url {
        // The DOM snapshot raced a commit from the navigation stream.
        return Ok(());
    }
    let title = state[1].as_str().unwrap_or("");
    if page.url.is_empty() || title != page.title {
        page.url = url.to_owned();
        page.title = title.to_owned();
        output.send(Event::Page {
            id,
            url: page.url.clone(),
            title: page.title.clone(),
            new_visit: false,
        })?;
    }
    if state[3] != "loading"
        && page.fetched_icon.as_deref() != Some(url)
        && let Ok(parsed) = Url::parse(url)
        && matches!(parsed.scheme(), "http" | "https")
    {
        page.fetched_icon = Some(url.to_owned());
        fetch_icon(parsed, state[2].as_str().map(str::to_owned), output.clone());
    }
    if url != "about:blank" {
        let complete = state[3] == "complete";
        let frame = driver.get("/screenshot")?;
        let frame = frame.as_str().context("Missing Ladybird screenshot")?;
        if frame != page.frame || complete != page.complete {
            let image = image::load_from_memory_with_format(
                &STANDARD.decode(frame)?,
                image::ImageFormat::Png,
            )?
            .into_rgba8();
            page.frame = frame.to_owned();
            page.complete = complete;
            output.send(Event::Frame {
                id,
                url: url.to_owned(),
                complete,
                image: Arc::new(image),
            })?;
        }
    }
    Ok(())
}

fn fetch_icon(url: Url, declared: Option<String>, output: mpsc::Sender<Event>) {
    thread::spawn(move || {
        let fallback = url.join("/favicon.ico").ok();
        let declared = declared
            .and_then(|icon| Url::parse(&icon).ok())
            .filter(|icon| icon.origin() == url.origin());
        let config = ureq::Agent::config_builder()
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(3)))
            .build();
        let http: ureq::Agent = config.into();
        for icon in declared.into_iter().chain(fallback) {
            let Ok(response) = http.get(icon.as_str()).call() else {
                continue;
            };
            let Ok(bytes) = response
                .into_body()
                .with_config()
                .limit(512 * 1024)
                .read_to_vec()
            else {
                continue;
            };
            if let Some(image) = decode_icon(&bytes) {
                let image = image::imageops::thumbnail(&image, 64, 64);
                let _ = output.send(Event::Icon {
                    url: url.into(),
                    image,
                });
                break;
            }
        }
    });
}

fn decode_icon(bytes: &[u8]) -> Option<RgbaImage> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(1024);
    limits.max_image_height = Some(1024);
    reader.limits(limits);
    if let Ok(image) = reader.decode() {
        return Some(image.into_rgba8());
    }
    let tree = resvg::usvg::Tree::from_data(bytes, &resvg::usvg::Options::default()).ok()?;
    let size = tree.size();
    let scale = 64.0 / size.width().max(size.height());
    let mut pixmap = resvg::tiny_skia::Pixmap::new(
        (size.width() * scale).ceil() as u32,
        (size.height() * scale).ceil() as u32,
    )?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    image::load_from_memory_with_format(&pixmap.encode_png().ok()?, image::ImageFormat::Png)
        .ok()
        .map(|image| image.into_rgba8())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires a working Ladybird WebDriver and permission to listen on loopback"]
    fn reports_ordered_visits_and_frames_across_tabs() {
        let (worker, events) = spawn();
        let ready = events.recv_timeout(Duration::from_secs(15)).unwrap();
        assert!(matches!(ready, Event::Ready), "{ready:?}");
        let first = "data:text/html,<title>First%20visit</title><h1>First</h1>";
        let second = "data:text/html,<title>Second%20visit</title><h1>Second</h1>";
        let third = "data:text/html,<title>Third%20visit</title><h1>Third</h1>";
        let mut visits = Vec::new();
        let mut expect_frame = |tab, expected| {
            let deadline = Instant::now() + Duration::from_secs(12);
            loop {
                match events
                    .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    .unwrap()
                {
                    Event::Page {
                        id,
                        url,
                        new_visit: true,
                        ..
                    } if url != "about:blank" => visits.push((id, url)),
                    Event::Frame { id, url, image, .. } if id == tab && url == expected => {
                        assert!(image.width() > 100);
                        break;
                    }
                    Event::Error(message) => panic!("{message}"),
                    _ => {}
                }
            }
        };
        worker.requests.send(Request::Resize(800, 500)).unwrap();
        worker
            .requests
            .send(Request::Navigate(first.into()))
            .unwrap();
        expect_frame(0, first);
        worker
            .requests
            .send(Request::Open(1, second.into()))
            .unwrap();
        expect_frame(1, second);
        worker.requests.send(Request::Select(0)).unwrap();
        worker
            .requests
            .send(Request::Navigate(third.into()))
            .unwrap();
        expect_frame(0, third);
        assert_eq!(
            visits,
            [(0, first.into()), (1, second.into()), (0, third.into())]
        );
    }
}
