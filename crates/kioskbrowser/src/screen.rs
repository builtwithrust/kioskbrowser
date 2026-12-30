//! The program's own screens: plain, readable from a distance, nothing loaded from anywhere.

use crate::settings::{IdentifyAs, SecondScreen, Show, Transition, word};

/// In place of the second screen's web page: an empty screen would look like a fault of the program.
pub fn second_failed(why: &str) -> String {
    let text = if why.contains("certificate") {
        "The browser does not trust this website. Its web address or the certificate has to be corrected."
    } else {
        "It keeps trying by itself."
    };
    message("This page can't be shown right now", text, why)
}

/// One photo after the other, whole and never cropped. Two are held at most; only the graphics chip moves them.
pub fn photos(folder: &str, transition: Transition, seconds: u64) -> String {
    format!(
        r#"<!doctype html><html lang="en"><meta charset="utf-8"><title>Kiosk Browser</title>
<style>
html,body{{margin:0;height:100%;overflow:hidden;background:#000;cursor:none}}
.photo{{position:fixed;inset:0;background:#000}}img{{width:100%;height:100%;object-fit:contain;display:block}}
#none{{position:fixed;inset:0;display:flex;align-items:center;justify-content:center;text-align:center;padding:0 8vw;
color:#9aa5c4;font:min(3vw,28px)/1.5 "Segoe UI",sans-serif;overflow-wrap:anywhere}}
</style><p id="none" hidden>No photos in {} yet</p>
<script>
const how = '{}', stay = {} * 1000, ways = {{
  fade: [{{opacity: 0}}],
  zoom_in: [{{opacity: 0, transform: 'scale(.6)'}}],
  zoom_out: [{{opacity: 0, transform: 'scale(1.5)'}}],
  slide_left: [{{transform: 'translateX(100%)'}}, {{transform: 'translateX(-100%)'}}],
  slide_right: [{{transform: 'translateX(-100%)'}}, {{transform: 'translateX(100%)'}}],
}}
const say = text => window.ipc.postMessage(text), bad = new Set
let list = [], now = '', shown = null, timer = 0, busy = false
function photos(found) {{
  list = found
  document.getElementById('none').hidden = !!list.length
  if (!list.length) {{ shown?.remove(); shown = null; now = '' }}
  else if (!list.includes(now)) next()
}}
async function next() {{
  if (busy) return
  busy = true
  clearTimeout(timer)
  // The one after the photo on the screen; a photo that can't be shown is passed over.
  const from = list.indexOf(now)
  for (let step = 1; step <= list.length; step++) {{
    const url = list[(from + step) % list.length]
    if (url === now) break
    const photo = new Image
    photo.src = url
    try {{ await photo.decode() }} catch {{
      if (!bad.has(url)) {{ bad.add(url); say(decodeURIComponent(new URL(url).pathname.slice(1))) }}
      continue
    }}
    if (list.includes(url)) {{ now = url; await show(photo) }}
    break
  }}
  busy = false
  timer = setTimeout(next, stay)
}}
async function show(photo) {{
  const old = shown
  shown = document.createElement('div')
  shown.className = 'photo'
  shown.append(photo)
  document.body.append(shown)
  const [start, end] = ways[how] ?? []
  if (old && start) {{
    const time = {{duration: Math.min(800, stay / 2), easing: 'ease-in-out', fill: 'both'}}
    if (end) old.animate([{{}}, end], time)
    await shown.animate([start, {{}}], time).finished
  }}
  old?.remove()
}}
say('ready')
</script></html>"#,
        escaped(folder),
        word(transition),
        seconds
    )
}

pub fn message(title: &str, text: &str, detail: &str) -> String {
    format!(
        r#"<!doctype html><html lang="en"><meta charset="utf-8"><title>Kiosk Browser</title>
<style>
body{{margin:0;height:100vh;display:flex;flex-direction:column;justify-content:center;align-items:center;text-align:center;
background:#16213f;color:#fff;font:min(4vw,28px)/1.4 "Segoe UI",sans-serif;user-select:none;cursor:default}}
h1{{font-size:min(8vw,64px);font-weight:600;margin:0 5vw}}p{{margin:.7em 8vw 0;opacity:.85}}
pre{{font:min(3vw,18px)/1.5 Consolas,monospace;white-space:pre-wrap;text-align:left;margin:1.5em 8vw 0;opacity:.75}}
</style><h1>{}</h1><p>{}</p><pre>{}</pre></html>"#,
        escaped(title),
        escaped(text),
        escaped(detail)
    )
}

/// What can be clicked in About. Nothing else leaves the program from there.
pub const LINKS: [&str; 2] = [
    concat!("mailto:", env!("CARGO_PKG_AUTHORS")),
    env!("CARGO_PKG_REPOSITORY"),
];

/// Behind About in the title bar and in the tray menu.
pub fn about() -> String {
    format!(
        r#"<!doctype html><html lang="en"><meta charset="utf-8"><title>About Kiosk Browser</title>
<style>
body{{margin:0;height:100vh;display:flex;flex-direction:column;justify-content:center;align-items:center;text-align:center;
background:#16213f;color:#fff;font:15px/1.5 "Segoe UI",sans-serif;cursor:default}}
svg{{width:96px;height:96px}}h1{{font-size:24px;font-weight:600;margin:12px 0 0}}p{{margin:0;color:#c3cbe3;user-select:text}}
#who{{margin-top:16px}}a{{color:#8ab4f8}}a:hover{{color:#fff}}:focus-visible{{outline:2px solid #8ab4f8;outline-offset:2px}}
</style>{}<h1>Kiosk Browser</h1><p>Version {}</p><p id="who">Author: <a href="{}">{}</a><br>GitHub: <a href="{}">{}</a></p></html>"#,
        include_str!("../../../assets/icon.svg"),
        env!("CARGO_PKG_VERSION"),
        escaped(LINKS[0]),
        escaped(env!("CARGO_PKG_AUTHORS")),
        escaped(LINKS[1]),
        escaped(env!("CARGO_PKG_REPOSITORY"))
    )
}

/// Asks for the website and the log folder, and on a page of its own for the second screen. `first`: the program is not
/// set up yet.
pub fn form(
    url: &str,
    (identify_as, agent): (IdentifyAs, &str),
    log: &str,
    (logged, only_xhr): (bool, bool),
    (second, photos): (&SecondScreen, &str),
    first: bool,
) -> String {
    let (title, text, button) = if first {
        (
            "Set up this kiosk",
            "The website then fills the whole screen. To close it, press Ctrl + Alt + Shift + Q.",
            "Save and start",
        )
    } else {
        (
            "Settings",
            "Saving starts the program again. Logs already written stay.",
            "Save and restart",
        )
    };
    let options = |of: &[(String, &str)], chosen: String| {
        of.iter()
            .map(|(value, text)| {
                let chosen = if *value == chosen { " selected" } else { "" };
                format!(r#"<option value="{value}"{chosen}>{text}</option>"#)
            })
            .collect::<String>()
    };
    let identify = options(
        &[
            (word(IdentifyAs::KioskBrowser), "Kiosk Browser (default)"),
            (word(IdentifyAs::Edge), "Microsoft Edge"),
            (word(IdentifyAs::Chrome), "Google Chrome"),
            (word(IdentifyAs::Firefox), "Firefox"),
            (word(IdentifyAs::SafariMac), "Safari on Mac"),
            (word(IdentifyAs::ChromeAndroid), "Chrome on Android"),
            (word(IdentifyAs::SafariIphone), "Safari on iPhone"),
            (word(IdentifyAs::Custom), "Custom…"),
        ],
        word(identify_as),
    );
    let show = options(
        &[
            (word(Show::Off), "Nothing"),
            (word(Show::Photos), "Photos from a folder"),
            (word(Show::Website), "A web page"),
        ],
        word(second.show),
    );
    let transition = options(
        &[
            (word(Transition::None), "None"),
            (word(Transition::Fade), "Fade"),
            (word(Transition::ZoomIn), "Zoom in"),
            (word(Transition::ZoomOut), "Zoom out"),
            (word(Transition::SlideLeft), "Slide left"),
            (word(Transition::SlideRight), "Slide right"),
        ],
        word(second.transition),
    );
    format!(
        r#"<!doctype html><html lang="en"><meta charset="utf-8"><title>Kiosk Browser</title>
<style>
*{{box-sizing:border-box}}
body{{margin:0;height:100vh;padding:28px 32px;display:flex;flex-direction:column;background:#16213f;color:#fff;
font:16px/1.45 "Segoe UI",sans-serif;cursor:default;user-select:none}}
h1{{font-size:26px;font-weight:600;margin:0 0 6px}}p{{margin:0;opacity:.85}}form{{display:contents}}
[hidden]{{display:none!important}}
.tabs{{display:flex;gap:4px;margin-top:14px;border-bottom:1px solid #4a5a86}}
.tabs button{{height:38px;border:0;border-bottom:3px solid transparent;border-radius:0;opacity:.75}}
.tabs [aria-selected=true]{{border-color:#fbbc04;opacity:1}}.row>div{{flex:1}}.row>div>*{{width:100%}}
label{{display:block;margin:16px 0 6px;font-weight:600}}.row{{display:flex;gap:8px}}
input,select{{flex:1;min-width:0;height:44px;padding:0 12px;font:inherit;color:#16213f;background:#fff;border:0;border-radius:6px}}
button{{height:44px;padding:0 18px;font:inherit;font-weight:600;border-radius:6px;border:1px solid #7385b8;
background:none;color:#fff;white-space:nowrap}}button:hover{{background:#ffffff1f}}
button.main{{background:#fbbc04;border-color:#fbbc04;color:#16213f}}button.main:hover{{background:#ffd24d}}
:focus-visible{{outline:3px solid #8ab4f8;outline-offset:2px}}
#why{{min-height:3em;margin:8px 0 0;color:#ffb4a8;opacity:1;overflow-wrap:anywhere}}
.switch{{display:flex;align-items:center;gap:12px;margin:18px 0 0;min-height:32px}}
input[role=switch]{{flex:none;appearance:none;width:52px;height:28px;padding:3px;border-radius:14px;background:#4a5a86}}
input[role=switch]::before{{content:"";display:block;width:22px;height:22px;border-radius:50%;background:#fff;transition:transform .15s}}
input[role=switch]:checked{{background:#34a853}}input[role=switch]:checked::before{{transform:translateX(24px)}}
#lost{{margin:4px 0 0;font-size:14px;color:#ffd24d;opacity:1}}form:has(#logged:checked) #lost{{display:none}}
small{{display:block;font-size:14px;font-weight:400;opacity:.85}}form:has(#logged:not(:checked)) #less{{display:none}}
.end{{margin-top:auto;display:flex;justify-content:flex-end;gap:8px}}
</style>
<form id="form"><h1>{title}</h1><p>{text}</p>
<div class="tabs" role="tablist"><button type="button" role="tab" id="tab1" aria-controls="main" aria-selected="true">Website and logs</button><button type="button" role="tab" id="tab2" aria-controls="second" aria-selected="false">Second screen</button></div>
<section id="main" role="tabpanel" aria-labelledby="tab1">
<label for="url">Website address</label>
<div class="row"><input id="url" value="{}" placeholder="https://www.example.com" inputmode="url" spellcheck="false" autocomplete="off" autofocus></div>
<label for="identify">Identify as</label>
<div class="row"><select id="identify">{identify}</select><input id="agent" value="{}" placeholder="Browser text to send" aria-label="Browser text to send" maxlength="512" spellcheck="false" autocomplete="off"></div>
<label for="log">Log folder</label>
<div class="row"><input id="log" value="{}" spellcheck="false" autocomplete="off"><button type="button" id="browse">Browse…</button></div>
<label class="switch"><input type="checkbox" role="switch" id="logged"{}><span>Log requests</span></label>
<p id="lost">Off: there is nothing to look at when the website goes wrong. Starts, stops and errors are still logged.</p>
<label class="switch" id="less"><input type="checkbox" role="switch" id="only"{}><span>Only XHR and fetch calls<small>Leaves out pages, scripts, styles, pictures and fonts. Forms and live messages stay.</small></span></label>
</section>
<section id="second" role="tabpanel" aria-labelledby="tab2" hidden>
<label for="show">Show on the second monitor</label>
<div class="row"><select id="show">{show}</select></div>
<div id="photos">
<label for="folder">Photo folder</label>
<div class="row"><input id="folder" value="{}" spellcheck="false" autocomplete="off"><button type="button" id="find">Browse…</button></div>
<div class="row"><div><label for="seconds">Seconds per photo</label><input id="seconds" value="{}" inputmode="numeric" autocomplete="off"></div>
<div><label for="transition">Transition</label><select id="transition">{transition}</select></div></div></div>
<div id="website">
<label for="page">Web page address</label>
<div class="row"><input id="page" value="{}" placeholder="https://www.example.com/menu" inputmode="url" spellcheck="false" autocomplete="off"></div></div>
<p id="extend" style="margin-top:16px"><small>Windows must extend the desktop: press Windows + P and choose Extend. The second monitor only displays: touching or clicking it does nothing.</small></p>
</section>
<p id="why" role="alert"></p>
<div class="end"><button type="button" id="close">Cancel</button><button class="main">{button}</button></div></form>
<script>
var at = id => document.getElementById(id), say = wish => window.ipc.postMessage(JSON.stringify(wish))
const failed = why => {{ at('why').textContent = why }}, picked = folder => {{ at(asked).value = folder; failed('') }}
let asked = 'log'
const browse = to => () => {{ asked = to; say({{do: 'browse'}}) }}, open = tab => {{
  for (const one of ['tab1', 'tab2']) {{
    at(one).setAttribute('aria-selected', one === tab)
    at(at(one).getAttribute('aria-controls')).hidden = one !== tab
  }}
}}, choose = () => {{ for (const one of ['photos', 'website']) at(one).hidden = at('show').value !== one; at('extend').hidden = at('show').value === 'off'; at('agent').hidden = at('identify').value !== 'custom' }}
at('tab1').onclick = () => open('tab1')
at('tab2').onclick = () => open('tab2')
at('show').onchange = at('identify').onchange = choose
choose()
at('form').onsubmit = event => {{ event.preventDefault(); failed(''); say({{do: 'save', url: at('url').value, identify_as: at('identify').value, agent: at('agent').value, log: at('log').value, logged: at('logged').checked, only_xhr: at('only').checked,
  second: {{show: at('show').value, photos: at('folder').value, seconds: at('seconds').value, transition: at('transition').value, website: at('page').value}}}}) }}
at('browse').onclick = browse('log')
at('find').onclick = browse('folder')
at('close').onclick = () => say({{do: 'close'}})
addEventListener('keydown', event => {{ if (event.key === 'Escape') say({{do: 'close'}}) }})
</script></html>"#,
        escaped(url),
        escaped(agent),
        escaped(log),
        if logged { " checked" } else { "" },
        if only_xhr { " checked" } else { "" },
        escaped(photos),
        second.interval(),
        escaped(&second.website)
    )
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_shown_and_never_run() {
        let html = super::message("Oh", "a & b", "<script>x</script>");
        assert!(
            html.contains("a &amp; b")
                && html.contains("&lt;script&gt;")
                && !html.contains("<script")
        );
    }

    #[test]
    fn the_second_screen_says_why_it_is_empty() {
        let html = super::second_failed("certificate is for another name");
        assert!(
            html.contains("can't be shown") && html.contains("certificate is for another name")
        );
        assert!(html.contains("web address or the certificate"));
        assert!(!super::second_failed("no network").contains("web address or the certificate"));
    }

    #[test]
    fn about_names_the_author_and_the_version() {
        let page = super::about();
        assert!(page.contains(&format!("Version {}<", env!("CARGO_PKG_VERSION"))));
        assert!(page.contains("<svg"));
        let readme = include_str!("../../../README.txt");
        for (what, known, link) in [
            (
                "Author",
                "builtwithrust@gmail.com",
                "mailto:builtwithrust@gmail.com",
            ),
            (
                "GitHub",
                "https://github.com/builtwithrust/kioskbrowser",
                "https://github.com/builtwithrust/kioskbrowser",
            ),
        ] {
            assert!(page.contains(&format!(r#"{what}: <a href="{link}">{known}</a>"#)));
            assert!(readme.contains(&format!("{what}: {known}")));
            assert!(LINKS.contains(&link));
        }
    }

    #[test]
    fn every_transition_is_known_to_the_page() {
        for (transition, name) in [
            (Transition::Fade, "fade"),
            (Transition::ZoomIn, "zoom_in"),
            (Transition::ZoomOut, "zoom_out"),
            (Transition::SlideLeft, "slide_left"),
            (Transition::SlideRight, "slide_right"),
        ] {
            let page = photos("<b>", transition, 4);
            assert!(page.contains(&format!("how = '{name}', stay = 4 * 1000")));
            assert!(page.contains(&format!("  {name}: [")) && page.contains("&lt;b&gt;"));
        }
        assert!(!photos("", Transition::None, 1).contains("  none: ["));
    }

    #[test]
    fn what_is_set_stands_in_the_form() {
        let html = super::form(
            "https://a.b/?a=1&b=\"><script>x",
            (IdentifyAs::KioskBrowser, ""),
            r"D:\logs",
            (true, false),
            (&SecondScreen::default(), ""),
            false,
        );
        assert!(html.contains("a=1&amp;b=&quot;&gt;&lt;script&gt;x\""));
        assert!(html.contains(r#"value="D:\logs""#) && html.contains("Save and restart"));
        assert!(
            super::form(
                "",
                (IdentifyAs::Edge, ""),
                "",
                (true, false),
                (&SecondScreen::default(), ""),
                true
            )
            .contains("Save and start")
        );
        assert!(html.contains(r#"id="logged" checked>"#));
        let second = SecondScreen {
            show: Show::Photos,
            interval_seconds: 7,
            transition: Transition::ZoomOut,
            website: "https://a/?\"b".into(),
            ..SecondScreen::default()
        };
        let other = super::form(
            "",
            (IdentifyAs::Custom, "a\"b/1"),
            "",
            (false, true),
            (&second, r"D:\menu"),
            false,
        );
        for part in [
            r#"value="photos" selected"#,
            r#"value="custom" selected"#,
            r#"id="agent" value="a&quot;b/1""#,
            r#"value="zoom_out" selected"#,
            r#"id="seconds" value="7""#,
            r#"id="folder" value="D:\menu""#,
            r#"value="https://a/?&quot;b""#,
        ] {
            assert!(other.contains(part), "{part}");
        }
        assert!(html.contains(r#"value="kiosk_browser" selected"#));
        assert!(html.contains(r#"id="only">"#));
        assert!(other.contains(r#"id="logged">"#) && other.contains(r#"id="only" checked>"#));
    }
}
