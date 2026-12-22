# Browsem

Browsem is an experimental desktop browser built in Rust with GPUI Kit 0.11 and the Ladybird engine.

- Click the site name or press **⌘L** on macOS or **Ctrl+L** elsewhere to edit the address or search directly in the header.
- Hover the top strip outside the site name, or the very top edge above it, for half a second, then scroll through a single chronological timeline of visits from every tab. The timeline keeps repeated visits and persists across restarts. Click a visit to open it in the current tab.
- Scroll the visible stack of favicons in the slim left strip to show the site title and preview beside it. The active webpage stays in place until you click a tab. The **+** button in the lower left opens a new tab.
- Favicons soften and fade toward the ends of each rail. The timeline shows the selected title in the header, with the preview below. The tab popover shows the selected title and preview together. Use Command or Ctrl with **[**, **]**, or **R** to go back, go forward, or reload.
- The top and left edges have the same thickness and form one continuous surface. On macOS 26 and later, SwiftUI Liquid Glass draws the surface and the attached previews. macOS 15 uses SwiftUI material, and Linux and Windows use the textured fallback. On supported Mac trackpads, the scrollers request Force Touch alignment feedback at each detent.

## Run locally

Install Rust and a recent [Ladybird build](https://github.com/LadybirdBrowser/ladybird/blob/master/Documentation/BuildInstructionsLadybird.md) with WebDriver and WebDriver BiDi. Keep WebDriver next to Ladybird and its helpers from the same build.

On macOS 15 or later, install the Xcode Command Line Tools with the macOS 26 SDK or later and run:

```sh
./script/build_and_run.sh
```

The script builds an ad-hoc-signed app at `dist/Browsem.app`. Browsem discovers WebDriver in the installed Ladybird app bundle under either `ladybird-driver` or `WebDriver`. Set `BROWSEM_WEBDRIVER` to use a different build. Press **⌘Q** to close an existing instance before relaunching a rebuilt bundle.

On Linux or Windows, install the [GPUI Kit platform prerequisites](https://gpui-kit.com/docs/installation/), put Ladybird's WebDriver on your path or set `BROWSEM_WEBDRIVER`, and run `cargo run --locked`. Ladybird's native Windows build is experimental. WSL2 can run the Linux build with a graphical desktop session.

Browsem uses a headless Ladybird session on an ephemeral loopback port. It copies viewport frames into GPUI and forwards basic clicks, scrolling, and keyboard input. The viewport currently refreshes through WebDriver screenshots, which limits frame rate and browser features such as text selection and drag interactions. The timeline records committed top-level navigations. A preview is available once a visit has rendered in the active tab. Browsing history and previews live in the platform's application data folder. Set `BROWSEM_DATA_DIR` to use a separate location.

## Model-based tab grouping

Copy `.env.example` to `.env` and set `BROWSEM_SYSTEM1_MODEL` to a low-latency model. Use `BROWSEM_SYSTEM1_API_URL` for the full OpenAI-compatible Chat Completions endpoint and set `BROWSEM_SYSTEM1_API_KEY` if the provider requires one. Process environment variables take precedence over the file. A packaged app can load the file from its application data directory or from `BROWSEM_CONFIG_FILE`.

With at least two sites open, scroll the left tab strip and click **Group tabs** in the popover. Browsem sends the titles, hostnames, and local numerical IDs of the open sites to the configured endpoint. It keeps the selected tab active, places related tabs together on the left rail, and shows the group name in each tab preview. A stale or invalid response leaves the tabs as they are.

## Checks

```sh
cargo test --locked
cargo test --locked reports_ordered_visits_and_frames_across_tabs -- --ignored
```

The second test needs a working Ladybird WebDriver on the machine.
