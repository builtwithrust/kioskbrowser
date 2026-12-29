//! Hides sign-in secrets and card numbers before anything reaches disk. Where a text can't be read for sure,
//! it hides too much rather than too little. Everything else stays exactly as it was sent.

use std::cmp::Reverse;
use std::collections::HashSet;
use std::ops::Range;

use serde_json::Value;

pub const HIDDEN: &str = "[redacted]";

const HEADERS: &[&str] = &["cookie", "setcookie", "authorization", "proxyauthorization"];
/// Compared without case, `-` and `_`. Names ending in `token` or `cardnumber` and holding `password` or `secret` are
/// hidden too. A card's number is also known by its digits, whatever it is called: `hide_cards`.
const FIELDS: &[&str] = &[
    "pin",
    "pwd",
    "passwd",
    "passcode",
    "passphrase",
    "pass",
    "userpass",
    "loginpass",
    "pincode",
    "userpin",
    "cardpin",
    "otp",
    "otpcode",
    "jwt",
    "apikey",
    "authorization",
    "pan",
    "cardno",
    "cardnum",
    "ccnumber",
    "ccno",
    "ccnum",
    "creditcard",
    "debitcard",
    "cvv",
    "cvv2",
    "cvc",
    "cvc2",
    "csc",
    "securitycode",
    "pinblock",
    "trackdata",
    "track1",
    "track2",
];

/// Secret as one word of a name: `user_pin`, `pinCode`, `new-otp`; not `shipping` or `spinner`.
const WORDS: [&str; 9] = [
    "pin",
    "pwd",
    "passwd",
    "passcode",
    "passphrase",
    "otp",
    "cvv",
    "cvc",
    "csc",
];

/// `{"name": "password", "value": "..."}`: where a name can stand, and where its value stands then.
const LABELS: [&str; 5] = ["name", "key", "field", "id", "label"];
const VALUES: [&str; 5] = ["value", "val", "content", "text", "data"];

const SCHEMES: [&str; 2] = ["Bearer ", "Basic "];
/// How many wrappings are opened: JSON in a form field in an address, and so on.
const DEPTH: u8 = 6;

#[derive(Debug, Clone, Default)]
pub struct Redactor {
    headers: HashSet<String>,
    fields: HashSet<String>,
}

/// An object or list whose end has not come yet, while a text is read.
#[derive(Default)]
struct Open {
    brace: u8,
    /// Where it starts, and which open object it belongs to, when it is the value of a field called `value`.
    value_from: Option<(usize, usize)>,
    /// One of its fields holds a secret's name.
    secret: bool,
    values: Vec<Range<usize>>,
}

impl Open {
    fn close(self, end: usize, base: usize, outer: &mut [Open], hide: &mut Vec<Range<usize>>) {
        if self.secret {
            hide.extend(self.values);
        }
        if let Some((from, owner)) = self.value_from
            && let Some(owner) = outer.get_mut(owner)
        {
            owner.values.push(base + from..base + end);
        }
    }
}

impl Redactor {
    /// The built-in names plus these.
    pub fn new(headers: &[String], fields: &[String]) -> Self {
        Self {
            headers: headers.iter().map(|name| plain(name)).collect(),
            fields: fields.iter().map(|name| plain(name)).collect(),
        }
    }

    pub fn header(&self, name: &str, value: &str) -> String {
        let named = self.is_secret(name);
        let name = plain(name);
        let telling = [
            "token", "secret", "apikey", "password", "auth", "session", "jwt",
        ];
        let secret = HEADERS.contains(&name.as_str())
            || telling.iter().any(|part| name.contains(part)) && !name.ends_with("authority")
            || self.headers.contains(&name)
            || named
            || self.is_secret(name.strip_prefix('x').unwrap_or(&name))
            || SCHEMES.iter().any(|scheme| starts_with(value, scheme));
        if secret {
            HIDDEN.to_owned()
        } else {
            // Referer and Location hold addresses, with whatever is in them.
            self.string(value, DEPTH)
                .unwrap_or_else(|| value.to_owned())
        }
    }

    fn is_secret(&self, field: &str) -> bool {
        [field, last_name(field)].into_iter().any(|raw| {
            let name = plain(raw);
            FIELDS.contains(&name.as_str())
                || name.ends_with("token")
                || name.ends_with("cardnumber")
                || name.contains("password")
                || name.contains("secret")
                || is_sign_in_session(&name)
                || WORDS.iter().any(|word| name.contains(word)) && has_secret_word(raw)
                || self.fields.contains(&name)
        })
    }

    /// A field's name given as a value. With a space in it, it is what a thing is called: "Secret Santa ticket".
    fn names_secret(&self, label: &str, text: &str) -> bool {
        LABELS.contains(&plain(label).as_str())
            && !text.contains(char::is_whitespace)
            && self.is_secret(text)
    }

    pub fn url(&self, url: &str) -> String {
        self.address(url, DEPTH)
    }

    /// A line for the events log, where a value ends at the next space.
    pub fn line(&self, line: &str) -> String {
        self.words(&self.beside(&self.coded(line, DEPTH)), false)
    }

    /// A request or response body, or a websocket message. Give it whole: cut it afterwards.
    pub fn body(&self, body: &str, mime: &str) -> String {
        if let Some(clean) = self.json(body, DEPTH) {
            return clean.unwrap_or_else(|| body.to_owned());
        }
        if let Some(clean) = self.multipart(body) {
            return clean;
        }
        let form = mime.to_ascii_lowercase().contains("x-www-form-urlencoded")
            || !body.contains(|c: char| c.is_whitespace() || c == '<')
                && body
                    .split('&')
                    .all(|pair| pair.split_once('=').is_some_and(|(name, _)| is_key(name)));
        if form {
            // Read a second time as plain text: it may only be called a form.
            return self.text(&self.form(body, DEPTH), DEPTH);
        }
        self.json_lines(body)
            .unwrap_or_else(|| self.text(body, DEPTH))
    }

    fn address(&self, url: &str, depth: u8) -> String {
        let end = url.find(['?', '#']).unwrap_or(url.len());
        let (base, rest) = url.split_at(end);
        let mut out = String::with_capacity(url.len());
        // `/c;jsessionid=1/d`: names and values in the path.
        for (index, part) in without_logins(base).split(';').enumerate() {
            if index == 0 {
                out.push_str(part);
                continue;
            }
            out.push(';');
            let (pair, path) = part.split_at(part.find('/').unwrap_or(part.len()));
            self.pair(pair, depth, &mut out);
            out.push_str(path);
        }
        let mut out = hide_cards(&out).unwrap_or(out);
        // A whole document instead of names and values: a `&` in it parts nothing.
        let end = rest.find('#').unwrap_or(rest.len());
        let query = rest[..end].strip_prefix('?').map(percent_decoded);
        if let Some(query) = query.filter(|query| query.starts_with(['{', '['])) {
            match self.string(&query, depth) {
                Some(clean) => out.extend(["?", &clean]),
                None => out.push_str(&rest[..end]),
            }
            if end < rest.len() {
                out.push_str(&self.address(&rest[end..], depth));
            }
            return out;
        }
        for part in rest.split_inclusive(['?', '#', '&']) {
            let (pair, mark) = match part.chars().next_back() {
                Some(mark @ ('?' | '#' | '&')) => (&part[..part.len() - 1], Some(mark)),
                _ => (part, None),
            };
            self.pair(pair, depth, &mut out);
            out.extend(mark);
        }
        out
    }

    fn form(&self, form: &str, depth: u8) -> String {
        // `f[0][name]=password&f[0][value]=...`: the names that belong to a secret's value.
        let split = |pair: &str| {
            let (name, value) = pair.split_once('=')?;
            let name = percent_decoded(name);
            let last = last_name(&name).to_owned();
            let group = name[..name.rfind(&last)?].to_owned();
            Some((group, last, percent_decoded(value)))
        };
        let groups: Vec<_> = form
            .split('&')
            .filter_map(split)
            .filter(|(_, last, value)| self.names_secret(last, value))
            .map(|(group, ..)| group)
            .collect();
        let mut out = String::with_capacity(form.len());
        for (index, pair) in form.split('&').enumerate() {
            if index > 0 {
                out.push('&');
            }
            if !groups.is_empty()
                && split(pair).is_some_and(|(group, last, value)| {
                    !value.is_empty() && is_value(&last) && groups.contains(&group)
                })
            {
                out.push_str(pair.split('=').next().unwrap_or_default());
                out.extend(["=", HIDDEN]);
                continue;
            }
            self.pair(pair, depth, &mut out);
        }
        out
    }

    fn pair(&self, pair: &str, depth: u8, out: &mut String) {
        let named = pair.split_once('=').and_then(|(name, value)| {
            let (key, whole) = (is_key(name), percent_decoded(name));
            // The beginning of a document names many things: only the last one is this value's.
            let its = if key { &whole } else { last_name(&whole) };
            let secret = !value.is_empty() && self.is_secret(its);
            (secret || key).then_some((name, value, secret))
        });
        let Some((name, value, secret)) = named else {
            // No name and value, but it can hold a document or a card's number.
            match self.string(&percent_decoded(&pair.replace('+', " ")), depth) {
                Some(clean) => out.push_str(&clean.replace('&', "%26")),
                None => out.push_str(pair),
            }
            return;
        };
        // `pin:12=34`: a name can hold the beginning of a secret, and the value is the rest of it.
        let inside = self.string(&percent_decoded(name), depth);
        match &inside {
            Some(clean) => out.push_str(&clean.replace('&', "%26")),
            None => out.push_str(name),
        }
        out.push('=');
        if secret || inside.is_some() && !value.is_empty() {
            out.push_str(HIDDEN);
            return;
        }
        // The value can hold an address, a form or a JSON document of its own.
        let decoded = percent_decoded(&value.replace('+', " "));
        match self.string(&decoded, depth) {
            Some(clean) => out.push_str(&clean.replace('&', "%26")),
            None => out.push_str(value),
        }
    }

    /// Text found inside something else. None: nothing to hide in it.
    fn string(&self, text: &str, depth: u8) -> Option<String> {
        let Some(depth) = depth.checked_sub(1) else {
            // Wrapped deeper than anyone does by accident: only what is plainly harmless passes.
            return match text.contains(['=', ':', '%']) {
                true => Some(HIDDEN.to_owned()),
                false => hide_cards(text),
            };
        };
        if let Some(clean) = self.json(text, depth) {
            return clean;
        }
        let mut clean = text.to_owned();
        if clean.contains("://") || clean.contains(['?', '#']) && clean.contains('=') {
            clean = self.address(&clean, depth);
        } else if clean.contains('&') && clean.contains('=') && !clean.contains(['<', '\n']) {
            clean = self.form(&clean, depth);
        }
        clean = self.text(&clean, depth);
        (clean != text).then_some(clean)
    }

    /// Several JSON documents, one a line.
    fn json_lines(&self, text: &str) -> Option<String> {
        let mut out = String::with_capacity(text.len());
        for line in text.split_inclusive('\n') {
            let bare = line.trim_end_matches(['\r', '\n']);
            if bare.trim().is_empty() {
                out.push_str(line);
                continue;
            }
            out.push_str(self.json(bare, DEPTH)?.as_deref().unwrap_or(bare));
            out.push_str(&line[bare.len()..]);
        }
        Some(out)
    }

    /// A form sent in parts, each with its name in a small head.
    fn multipart(&self, body: &str) -> Option<String> {
        let boundary = body
            .lines()
            .next()
            .filter(|line| line.len() > 2 && line.starts_with("--"))?;
        if !body.to_ascii_lowercase().contains("content-disposition") {
            return None;
        }
        let mut out = String::with_capacity(body.len());
        for (index, part) in body.split(boundary).enumerate() {
            if index > 0 {
                out.push_str(boundary);
            }
            let head_end = part
                .find("\r\n\r\n")
                .map(|at| at + 4)
                .or_else(|| part.find("\n\n").map(|at| at + 2));
            let Some((head, content)) = head_end.map(|at| part.split_at(at)) else {
                out.push_str(part);
                continue;
            };
            let value = content.trim_end_matches(['\r', '\n']);
            out.push_str(head);
            if !value.is_empty()
                && part_name(head).is_none_or(|name| self.is_secret(&percent_decoded(name)))
            {
                out.push_str(HIDDEN);
            } else {
                out.push_str(self.string(value, DEPTH).as_deref().unwrap_or(value));
            }
            out.push_str(&content[value.len()..]);
        }
        Some(out)
    }

    /// None: not a JSON object or list. Some(None): nothing to hide in it.
    fn json(&self, text: &str, depth: u8) -> Option<Option<String>> {
        if !text.trim_start().starts_with(['{', '[']) {
            return None;
        }
        let mut value: Value = serde_json::from_str(text).ok()?;
        Some(self.value(&mut value, depth).then(|| value.to_string()))
    }

    /// Whether anything was hidden.
    fn value(&self, value: &mut Value, depth: u8) -> bool {
        match value {
            Value::Object(map) => {
                let mut hid = false;
                let named = map.iter().any(|(name, value)| {
                    value
                        .as_str()
                        .is_some_and(|text| self.names_secret(name, text))
                });
                for (name, value) in map.iter_mut() {
                    if self.is_secret(name) || named && is_value(name) {
                        if !value.is_null() {
                            *value = HIDDEN.into();
                            hid = true;
                        }
                    } else {
                        hid |= self.value(value, depth);
                    }
                }
                hid
            }
            Value::Array(items) => items
                .iter_mut()
                .fold(false, |hid, item| self.value(item, depth) | hid),
            // An address with a token in it, JSON inside a string, a receipt.
            Value::String(text) => self
                .string(text, depth)
                .map(|clean| *text = clean)
                .is_some(),
            Value::Number(number) => {
                let card = hide_cards(&number.to_string()).is_some();
                if card {
                    *value = HIDDEN.into();
                }
                card
            }
            _ => false,
        }
    }

    /// XML, form parts, broken JSON, plain text: hides what follows a secret's name.
    fn text(&self, text: &str, depth: u8) -> String {
        self.words(&self.beside(&self.coded(text, depth)), true)
    }

    /// Values whose name stands beside them, in tags and between braces.
    fn beside(&self, text: &str) -> String {
        let text = self.tags(text);
        self.braces(&text).unwrap_or(text)
    }

    /// `{"name": "password", "value": "..."}` in a text that is no JSON as a whole. None: there is none.
    fn braces(&self, text: &str) -> Option<String> {
        let mut hide = Vec::new();
        self.find_beside(text, 0, DEPTH, &mut hide);
        if hide.is_empty() {
            return None;
        }
        hide.sort_by_key(|at| (at.start, Reverse(at.end)));
        let (mut out, mut kept) = (String::with_capacity(text.len()), 0);
        for at in hide {
            // It starts inside one that is hidden already, and can end behind it.
            if at.start < kept {
                kept = kept.max(at.end);
                continue;
            }
            out.push_str(&text[kept..at.start]);
            out.push_str(HIDDEN);
            kept = at.end;
        }
        Some(out + &text[kept..])
    }

    /// Adds where the values to hide are. `base`: where this text starts in the whole one. Reads it once, forward.
    fn find_beside(&self, text: &str, base: usize, depth: u8, hide: &mut Vec<Range<usize>>) {
        let bytes = text.as_bytes();
        let mut open: Vec<Open> = Vec::new();
        // Which of them are objects.
        let mut objects: Vec<usize> = Vec::new();
        // The next bracket is the value of a field called `value`.
        let mut is_a_value = false;
        // A quote can start a text here, unlike the one in `don't`.
        let mut may_quote = true;
        // How many were open at the last quote that never closes. Where those end can't be known: a bracket behind the
        // quote can be a part of its text.
        let mut unsure = 0;
        // Quotes that have no closing one from here on: looked for once.
        let mut unclosed: Vec<(u8, usize)> = Vec::new();
        let mut quoted = |start: usize, quote: u8, slashes: usize| {
            if unclosed.contains(&(quote, slashes)) {
                return None;
            }
            let found = quoted_len(&text[start..], quote, slashes);
            if found.is_none() {
                unclosed.push((quote, slashes));
            }
            found
        };
        let mut at = 0;
        while at < text.len() {
            match bytes[at] {
                brace @ (b'{' | b'[') => {
                    let owner = objects.last().copied();
                    let is_a_value = std::mem::take(&mut is_a_value);
                    if brace == b'{' {
                        objects.push(open.len());
                    }
                    open.push(Open {
                        brace,
                        value_from: owner.filter(|_| is_a_value).map(|owner| (at, owner)),
                        ..Open::default()
                    });
                    may_quote = true;
                    at += 1;
                }
                brace @ (b'}' | b']') => {
                    at += 1;
                    may_quote = false;
                    if brace == b'}' {
                        objects.pop();
                    }
                    let opening = if brace == b'}' { b'{' } else { b'[' };
                    // A `]` that closes nothing is passed over; a `}` also ends the lists left open in it.
                    if open.last().is_some_and(|last| last.brace == opening) || brace == b'}' {
                        while let Some(last) = open.pop() {
                            let done = last.brace == opening;
                            let end = if open.len() < unsure {
                                unsure = open.len();
                                text.len()
                            } else {
                                at
                            };
                            last.close(end, base, &mut open, hide);
                            if done {
                                break;
                            }
                        }
                    }
                }
                b'"' | b'\'' | b'\\' => {
                    let slashes = run_of_slashes(&text[at..]);
                    let quote = at + slashes;
                    if !may_quote || !matches!(bytes.get(quote), Some(b'"' | b'\'')) {
                        at = quote + usize::from(slashes == 0);
                        continue;
                    }
                    let start = quote + 1;
                    may_quote = false;
                    // Without a closing quote it is a sign like any other.
                    let Some((len, after)) = quoted(start, bytes[quote], slashes) else {
                        unsure = open.len();
                        at = start;
                        continue;
                    };
                    // A field's name is read as any other word.
                    if text[start + after..].trim_start().starts_with([':', '=']) {
                        at = start;
                        continue;
                    }
                    self.find_inside(&text[start..start + len], base + start, depth, hide);
                    at = start + after;
                }
                b',' | b':' | b'(' | b'=' => {
                    may_quote = true;
                    at += 1;
                }
                byte if byte.is_ascii_whitespace() => at += 1,
                _ => {
                    may_quote = false;
                    let Some(end) = text[at..].find(|c| !is_word(c)).filter(|len| *len > 0) else {
                        // No word: one sign, or the last word, with nothing behind it.
                        let c = text[at..].chars().next().unwrap_or_default();
                        at = if is_word(c) {
                            text.len()
                        } else {
                            at + c.len_utf8()
                        };
                        continue;
                    };
                    let word = &text[at..at + end];
                    at += end;
                    let label = LABELS.contains(&plain(word).as_str());
                    let now_open = open.len();
                    // The nearest object, also when a list in it was never closed.
                    let Some(object) = objects.last().map(|at: &usize| &mut open[*at]) else {
                        continue;
                    };
                    if !label && !is_value(word) {
                        continue;
                    }
                    let Some(from) = value_from(text, at) else {
                        continue;
                    };
                    at = from;
                    let slashes = run_of_slashes(&text[from..]);
                    let quote = from + slashes;
                    let (value, after) = match bytes.get(quote) {
                        Some(b'{' | b'[') if slashes == 0 => {
                            is_a_value = !label;
                            continue;
                        }
                        Some(b'"' | b'\'') => {
                            let start = quote + 1;
                            match quoted(start, bytes[quote], slashes) {
                                Some((len, after)) => (start..start + len, start + after),
                                // Its value can be all that follows; what follows is read as well.
                                None => {
                                    unsure = now_open;
                                    (start..text.len(), start)
                                }
                            }
                        }
                        _ => {
                            let end = text[from..]
                                .find([',', '}', ']', ';', '\r', '\n'])
                                .map_or(text.len(), |len| from + len);
                            (from..end, end)
                        }
                    };
                    let inner = &text[value.clone()];
                    if label {
                        object.secret |= self.names_secret(word, inner.trim());
                    } else if !inner.is_empty() {
                        object.values.push(base + value.start..base + value.end);
                    }
                    if after >= value.end {
                        self.find_inside(inner, base + value.start, depth, hide);
                    }
                    at = after;
                }
            }
        }
        while let Some(last) = open.pop() {
            last.close(text.len(), base, &mut open, hide);
        }
    }

    /// A quoted text can hold a document of its own.
    fn find_inside(&self, text: &str, base: usize, depth: u8, hide: &mut Vec<Range<usize>>) {
        if !text.contains('{') {
            return;
        }
        match depth.checked_sub(1) {
            Some(depth) => self.find_beside(text, base, depth, hide),
            // Wrapped deeper than anyone does by accident.
            None => hide.push(base..base + text.len()),
        }
    }

    /// `<input name="password" value="...">`, in any order, `<add key="password">...</add>`, and both
    /// `<add key="password">` and `<name>password</name>` with a `<value>...</value>` behind it.
    fn tags(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let (mut kept, mut from) = (0, 0);
        while let Some(open) = text[from..].find('<').map(|at| from + at) {
            from = open + 1;
            if !text[from..].starts_with(|c: char| c.is_ascii_alphabetic()) {
                continue;
            }
            let (attributes, end) = attributes(text, from);
            from = end;
            let inside = end..text[end..].find('<').map_or(text.len(), |at| end + at);
            let by_text =
                self.names_secret(tag_name(&text[open + 1..]), text[inside.clone()].trim());
            if !by_text
                && !attributes
                    .iter()
                    .any(|(name, at)| self.names_secret(name, &text[at.clone()]))
            {
                continue;
            }
            let mut hide: Vec<_> = attributes
                .into_iter()
                .filter(|(name, at)| is_value(name) && !at.is_empty())
                .map(|(_, at)| at)
                .collect();
            if hide.is_empty() {
                let blank = text[inside.clone()].trim().is_empty();
                if by_text || blank {
                    hide.extend(next_value(text, inside.end, by_text));
                } else if text[..end].ends_with('>') && !text[..end].ends_with("/>") {
                    hide.push(inside);
                }
            }
            for at in hide {
                out.push_str(&text[kept..at.start]);
                out.push_str(HIDDEN);
                kept = at.end;
                from = from.max(at.end);
            }
        }
        out + &text[kept..]
    }

    /// Names and `=` can be written as %-codes: hides what those hold.
    fn coded(&self, text: &str, depth: u8) -> String {
        if !text.contains('%') {
            return text.to_owned();
        }
        let mut out = String::with_capacity(text.len());
        for chunk in text.split_inclusive(char::is_whitespace) {
            if !chunk.contains('%') {
                out.push_str(chunk);
                continue;
            }
            let bare = chunk.trim_end();
            // As an address first: decoded, a `&` inside a secret would look like its end.
            let clean = if bare.contains('?') {
                self.address(bare, depth)
            } else if bare.contains('=') {
                self.form(bare, depth)
            } else {
                bare.to_owned()
            };
            let decoded = percent_decoded(&clean);
            let inner = (decoded != clean)
                .then(|| self.string(&decoded, depth))
                .flatten();
            out.push_str(&inner.unwrap_or(clean));
            out.push_str(&chunk[bare.len()..]);
        }
        out
    }

    /// `wide`: a bare value goes on to the end of its line, spaces and all.
    fn words(&self, text: &str, wide: bool) -> String {
        let mut out = String::with_capacity(text.len());
        let text = without_logins(text);
        let mut rest = text.as_str();
        while let Some(start) = rest.find(is_word) {
            let word_end = rest[start..]
                .find(|c| !is_word(c))
                .map_or(rest.len(), |len| start + len);
            let (word, after) = (&rest[start..word_end], &rest[word_end..]);
            out.push_str(&rest[..start]);
            let before = out.len();
            out.push_str(word);
            rest = after;
            if !self.is_secret(word) {
                continue;
            }
            if let Some((skip, hide)) = secret_after(&out[..before], word, after, wide)
                && hide > 0
            {
                out.push_str(&after[..skip]);
                out.push_str(HIDDEN);
                rest = &after[skip + hide..];
            }
        }
        out.push_str(rest);
        hide_cards(&out).unwrap_or(out)
    }
}

/// Card numbers, known by how they begin, their length and their check digit, in one piece or in groups. None: there is
/// none. Barcodes, times and most order numbers have another length or beginning.
fn hide_cards(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let digits_from = |from: usize| {
        bytes[from..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count()
    };
    let (mut out, mut kept, mut at) = (String::new(), 0, 0);
    while at < bytes.len() {
        let first = digits_from(at);
        if first == 0 {
            at += 1;
            continue;
        }
        let mut before = text[..at].chars().rev();
        // `0.4111`: a fraction. `a4111`: part of a name.
        let apart = match before.next() {
            Some('.') => !before.next().is_some_and(|c| c.is_ascii_digit()),
            before => !before.is_some_and(char::is_alphanumeric),
        };
        let (mut digits, mut end, mut groups) = (text[at..at + first].to_owned(), at + first, 1);
        let mut found = None;
        while apart && digits.len() <= 19 {
            let after = text[end..].chars().next();
            let whole = !after.is_some_and(char::is_alphanumeric)
                && !(after == Some('.') && digits_from(end + 1) > 0);
            if whole && (groups != 2 || matches!(digits.len(), 16 | 19)) && is_card(&digits) {
                found = Some(end);
                break;
            }
            let next = match after {
                Some(' ' | '-') => digits_from(end + 1),
                _ => 0,
            };
            // 4-4-4-4, 4-6-5, 8-8, 6-13, and a short last group as in 4-4-4-4-3.
            let group = matches!(next, 4..=6 | 8)
                || next == 13 && first == 6
                || (1..=3).contains(&next) && digits.len() >= 12;
            if !group || !matches!(first, 4..=6 | 8) {
                break;
            }
            digits.push_str(&text[end + 1..end + 1 + next]);
            end += 1 + next;
            groups += 1;
        }
        match found {
            Some(end) => {
                out.push_str(&text[kept..at]);
                out.push_str(HIDDEN);
                (kept, at) = (end, end);
            }
            None => at += first,
        }
    }
    (kept > 0).then(|| out + &text[kept..])
}

fn is_card(digits: &str) -> bool {
    let start = |len: usize| digits.get(..len).and_then(|text| text.parse::<u32>().ok());
    let (Some(two), Some(three), Some(four)) = (start(2), start(3), start(4)) else {
        return false;
    };
    let known = match digits.len() {
        14 => matches!(two, 36 | 38 | 39) || matches!(three, 300..=305),
        15 => matches!(two, 34 | 37),
        16 => {
            matches!(two, 40..=49 | 51..=55 | 62 | 65)
                || matches!(three, 644..=649)
                || matches!(four, 2221..=2720 | 3528..=3589 | 6011)
        }
        17..=19 => two == 62,
        _ => false,
    };
    let sum: u32 = digits
        .bytes()
        .rev()
        .enumerate()
        .map(
            |(place, digit)| match (place % 2, u32::from(digit - b'0')) {
                (1, digit) if digit > 4 => digit * 2 - 9,
                (1, digit) => digit * 2,
                (_, digit) => digit,
            },
        )
        .sum();
    known && sum.is_multiple_of(10)
}

/// `card[cvv]`, `card.cvv`, `card['cvv']`, `payForm:cvv` are ways to write a field in a form.
fn last_name(field: &str) -> &str {
    field
        .trim_end_matches([']', '\'', '"'])
        .rsplit(['[', '.', ':', ',', '\'', '"'])
        .next()
        .unwrap_or(field)
}

/// A name as forms and addresses have them, not the beginning of a document that holds a `=`.
fn is_key(name: &str) -> bool {
    !percent_decoded(name).contains(['{', '(', '<', '"'])
}

fn is_value(name: &str) -> bool {
    VALUES.contains(&plain(name).as_str())
}

/// `value` of `<ns:value a="b">`, given from behind the `<`.
fn tag_name(text: &str) -> &str {
    let end = text
        .find(|c: char| !is_word(c) && c != ':')
        .unwrap_or(text.len());
    text[..end].rsplit(':').next().unwrap_or_default()
}

/// What the `<value>` that starts here holds; `closing`: a closing tag stands before it.
fn next_value(text: &str, mut at: usize, closing: bool) -> Option<Range<usize>> {
    if closing {
        if !text[at..].starts_with("</") {
            return None;
        }
        at += text[at..].find('>')? + 1;
        at = text.len() - text[at..].trim_start().len();
    }
    let tag = text[at..].strip_prefix('<')?;
    if !is_value(tag_name(tag)) {
        return None;
    }
    let (_, start) = attributes(text, at + 1);
    let end = text[start..]
        .find("</")
        .map_or(text.len(), |len| start + len);
    (start < end && !text[..start].ends_with("/>")).then_some(start..end)
}

/// The names in a tag and where their values are, from behind its `<`; and where the tag ends.
fn attributes(text: &str, from: usize) -> (Vec<(&str, Range<usize>)>, usize) {
    let skip = |from: usize, what: fn(char) -> bool| {
        text[from..]
            .find(|c| !what(c))
            .map_or(text.len(), |len| from + len)
    };
    let in_name = |c: char| !c.is_whitespace() && !matches!(c, '=' | '>' | '<');
    let mut found = Vec::new();
    // Behind the tag's own name.
    let mut at = skip(from, in_name);
    loop {
        at = skip(at, char::is_whitespace);
        match text[at..].chars().next() {
            None | Some('<') => return (found, at),
            Some('>') => return (found, at + 1),
            Some('=') => {
                at += 1;
                continue;
            }
            _ => {}
        }
        let name = at..skip(at, in_name);
        at = skip(name.end, char::is_whitespace);
        if !text[at..].starts_with('=') {
            continue;
        }
        at = skip(at + 1, char::is_whitespace);
        // `\\"` where the tag stands in a text of JSON.
        let quote = skip(at, |c| c == '\\');
        let value = if text[quote..].starts_with(['"', '\'']) {
            let quote = &text[at..=quote];
            let start = at + quote.len();
            let end = text[start..]
                .find(quote)
                .map_or(text.len(), |len| start + len);
            at = (end + quote.len()).min(text.len());
            start..end
        } else {
            let start = at;
            at = skip(at, |c| !c.is_whitespace() && !matches!(c, '>' | '<'));
            start..at
        };
        found.push((&text[name], value));
    }
}

/// Where the value of a secret starts and how long it is, counted from the end of its name.
fn secret_after(before: &str, word: &str, after: &str, wide: bool) -> Option<(usize, usize)> {
    // <password>value</password>, also with a prefix or attributes
    let tag = before
        .trim_end_matches(|c| is_word(c) || c == ':')
        .ends_with('<');
    if tag {
        let open = after.find('>')?;
        if after[..open].ends_with('/') {
            return None;
        }
        let value = open + 1;
        // The closing tag's prefix, if any, is hidden along: harmless.
        let closing = format!("{word}>");
        let end = after[value..]
            .find(&closing)
            .map_or(after.len() - value, |at| {
                after[value..value + at].rfind("</").unwrap_or(at)
            });
        return Some((value, end));
    }
    // password=value, "password": "value", password: value
    let spaces = |from: usize| {
        from + after[from..].len() - after[from..].trim_start_matches([' ', '\t']).len()
    };
    // or, inside a form, user[password]=value
    let mut at = after.len() - after.trim_start_matches(['\\', '"', '\'', ']']).len();
    let in_form = after[..at].contains(']');
    at = spaces(at);
    if !after[at..].starts_with([':', '=']) {
        return None;
    }
    at = spaces(at + 1);
    for scheme in SCHEMES {
        if starts_with(&after[at..], scheme) {
            at += scheme.len();
        }
    }
    let value = &after[at..];
    let quote_len = value.len() - value.trim_start_matches('\\').len() + 1;
    let quoted = value
        .get(..quote_len)
        .filter(|quote| quote.ends_with(['"', '\'']));
    let (skip, end) = match quoted {
        // `\"` inside a plain quoted value does not end it.
        Some(quote) => {
            let mark = quote.as_bytes()[quote.len() - 1];
            let inner = &value[quote.len()..];
            let len = quoted_len(inner, mark, quote.len() - 1).map_or(inner.len(), |(len, _)| len);
            (quote.len(), len)
        }
        None if value.starts_with(['[', '{']) => (0, bracketed(value)),
        None => {
            // After a name in quotes this is JSON, with more fields behind it; else take no chances.
            let json = !in_form && after.starts_with(['\\', '"', '\'']);
            let ends: &[char] = match (json, wide) {
                (true, _) => &[',', '}', ']', '\r', '\n'],
                (false, true) => &['&', '<', '\r', '\n'],
                (false, false) => &['&', '<', '"', ' ', '\r', '\n'],
            };
            (0, value.find(ends).unwrap_or(value.len()))
        }
    };
    Some((at + skip, end))
}

fn run_of_slashes(text: &str) -> usize {
    text.len() - text.trim_start_matches('\\').len()
}

/// The length of a quoted text, and with its closing quote. `slashes`: how many stand before its quotes, as in
/// `{\"a\": \"b\"}` inside another text. A quote with more of them belongs to the text.
/// None: it never ends.
fn quoted_len(text: &str, quote: u8, slashes: usize) -> Option<(usize, usize)> {
    let mut run = 0;
    for (at, byte) in text.bytes().enumerate() {
        if byte == b'\\' {
            run += 1;
            continue;
        }
        if byte == quote && (run / (slashes + 1)).is_multiple_of(2) {
            return Some((at - run.min(slashes), at + 1));
        }
        run = 0;
    }
    None
}

/// Where the value of a field starts, given the end of its name. None: it was no field's name.
fn value_from(text: &str, name_end: usize) -> Option<usize> {
    let rest = text[name_end..].trim_start_matches(['\\', '"', '\'']);
    let rest = rest.trim_start();
    let rest = rest
        .strip_prefix("=>")
        .or_else(|| rest.strip_prefix([':', '=']))?;
    Some(text.len() - rest.trim_start().len())
}

/// The length of a list or object, to its closing bracket or the end.
fn bracketed(text: &str) -> usize {
    let (mut depth, mut quoted, mut escaped) = (0_u32, false, false);
    for (at, c) in text.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '"' => quoted = !quoted,
            '[' | '{' if !quoted => depth += 1,
            ']' | '}' if !quoted => {
                depth -= 1;
                if depth == 0 {
                    return at + 1;
                }
            }
            _ => {}
        }
    }
    text.len()
}

/// The `name` of a form's part, not its `filename`.
fn part_name(head: &str) -> Option<&str> {
    let at = head
        .match_indices("name=")
        .find(|(at, _)| !head[..*at].ends_with(is_word))?
        .0
        + "name=".len();
    let value = &head[at..];
    match value.strip_prefix('"') {
        Some(value) => value.split('"').next(),
        None => value.split([';', '\r', '\n']).next().map(str::trim),
    }
}

fn starts_with(text: &str, start: &str) -> bool {
    text.get(..start.len())
        .is_some_and(|text| text.eq_ignore_ascii_case(start))
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '-'
}

/// Whether one of the words a name is made of is a secret's. Digits part words too: `pin1`.
fn has_secret_word(name: &str) -> bool {
    let chars: Vec<char> = name.chars().collect();
    let mut word = String::new();
    for (at, &c) in chars.iter().enumerate() {
        // `userPin`, and `PINCode`, where the next word starts at its last capital.
        let starts = c.is_uppercase()
            && at > 0
            && (chars[at - 1].is_lowercase()
                || chars[at - 1].is_uppercase()
                    && chars.get(at + 1).is_some_and(|next| next.is_lowercase()));
        if starts || !c.is_alphabetic() {
            if WORDS.contains(&word.as_str()) {
                return true;
            }
            word.clear();
        }
        if c.is_alphabetic() {
            word.extend(c.to_lowercase());
        }
    }
    WORDS.contains(&word.as_str())
}

fn plain(name: &str) -> String {
    name.chars()
        .filter(|c| !matches!(c, '-' | '_'))
        .flat_map(char::to_lowercase)
        .collect()
}

/// `https://user:password@host` without the user and password, wherever it is in the text.
fn without_logins(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let (before, host) = rest.split_at(at + "://".len());
        out.push_str(before);
        let end = host
            .find(|c: char| c.is_whitespace() || "/?#\"'<>\\".contains(c))
            .unwrap_or(host.len());
        rest = match host[..end].rfind('@') {
            Some(at) => {
                out.push_str(HIDDEN);
                &host[at..]
            }
            None => host,
        };
    }
    out.push_str(rest);
    out
}

/// `SHOP_SESS_USER`, `PHPSESSID`, `JSESSIONID`; not a till's `session` or `pos_session_id`, not an `assessment`.
fn is_sign_in_session(name: &str) -> bool {
    let whose = ["sessionid", "sessionkey"]
        .into_iter()
        .find_map(|end| name.strip_suffix(end));
    if let Some(whose) = whose {
        let tills = ["pos", "till", "cash", "drawer", "register", "shift"];
        return !tills.iter().any(|till| whose.ends_with(till));
    }
    name.match_indices("sess").any(|(at, sess)| {
        let after = &name[at + sess.len()..];
        !after.starts_with("ion") && !(name[..at].ends_with("as") && after.starts_with("ment"))
    })
}

fn percent_decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let code = (bytes[at] == b'%')
            .then(|| bytes.get(at + 1..at + 3))
            .flatten()
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        out.push(code.unwrap_or(bytes[at]));
        at += if code.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(text: &str) -> String {
        Redactor::default().body(text, "")
    }

    #[test]
    fn a_sale_is_kept_to_the_digit() {
        let sale = r#"{ "total": 185.50, "tendered":200.00, "change": 14.50, "order":"ORD-1", "id": 12345678901234567890 }"#;
        assert_eq!(body(sale), sale, "nothing to hide: byte for byte");
        let with_pin = r#"{"total":185.50,"pin":"1234","change":14.50}"#;
        assert_eq!(
            body(with_pin),
            r#"{"total":185.50,"pin":"[redacted]","change":14.50}"#
        );
    }

    #[test]
    fn secrets_in_json_at_any_depth() {
        let text = r#"{"a":[{"Access_Token":"X1"},{"card":{"cardNumber":4111,"cvv":["X1"]}}],"newPassword":{"v":"X1"},
            "raw":"{\"refreshToken\":\"X1\",\"total\":5.10}","next":"https://a.b/c?token=X1&n=2","p\u0069n":"X1"}"#;
        let clean = body(text);
        assert!(!clean.contains("X1") && !clean.contains("4111"), "{clean}");
        assert!(clean.contains("5.10") && clean.contains("n=2"), "{clean}");
    }

    /// As a real site names what its sign-in gave it. A till's session is something else, and part of the proof.
    #[test]
    fn what_a_sign_in_left_is_hidden() {
        let form = "SHOP_SESS_EMPLOYEE=X1&LOGINSESSCHECK=X1&phpsessid=X1&pos_sess_id=X1&total=5.50&pos_session_id=8";
        assert_eq!(
            body(form),
            "SHOP_SESS_EMPLOYEE=[redacted]&LOGINSESSCHECK=[redacted]&phpsessid=[redacted]&pos_sess_id=[redacted]&total=5.50&pos_session_id=8"
        );
        let words = r#"{"assessment":1,"possession":"a","sessions":3,"session_total":185.50}"#;
        assert_eq!(body(words), words);
    }

    #[test]
    fn ordinary_words_are_not_secrets() {
        for text in [
            r#"{"pinned":true,"company":"Pan de Manila","tokens":3,"japan":1,"shipping":"x","panel":2}"#,
            "spinning=1&expand=2",
        ] {
            assert_eq!(body(text), text);
        }
    }

    #[test]
    fn secrets_in_other_texts() {
        for (text, clean) in [
            (
                "<a><password>X1</password><total>5.50</total></a>",
                "<a><password>[redacted]</password><total>5.50</total></a>",
            ),
            (
                r#"<s:Pin type="n">X1</s:Pin><t>5</t>"#,
                r#"<s:Pin type="n">[redacted]</s:Pin><t>5</t>"#,
            ),
            ("<token/><t>5</t>", "<token/><t>5</t>"),
            ("<password>X1", "<password>[redacted]"),
            (
                r#"<c cvv="X1" total="5"/>"#,
                r#"<c cvv="[redacted]" total="5"/>"#,
            ),
            (
                r#"cb({"pin":"X\"1","total":5.50})"#,
                r#"cb({"pin":"[redacted]","total":5.50})"#,
            ),
            (
                r#"{"total":5,"password":"X1"#,
                r#"{"total":5,"password":"[redacted]"#,
            ),
            (
                r#"cb("{\"pin\":\"X1\",\"total\":5}")"#,
                r#"cb("{\"pin\":\"[redacted]\",\"total\":5}")"#,
            ),
            (
                "Authorization: Bearer X1\ntotal: 5",
                "Authorization: Bearer [redacted]\ntotal: 5",
            ),
            (
                "user=a&password=X1&total=5.50",
                "user=a&password=[redacted]&total=5.50",
            ),
            (
                "--b\r\nContent-Disposition: form-data; name=\"password\"\r\n\r\nX1\r\n--b\r\nContent-Disposition: form-data; name=\"total\"\r\n\r\n5\r\n--b--",
                "--b\r\nContent-Disposition: form-data; name=\"password\"\r\n\r\n[redacted]\r\n--b\r\nContent-Disposition: form-data; name=\"total\"\r\n\r\n5\r\n--b--",
            ),
            ("the pin pad is ready", "the pin pad is ready"),
            ("ñ password=é1 ñ\nñ", "ñ password=[redacted]\nñ"),
        ] {
            assert_eq!(body(text), clean, "from {text}");
        }
    }

    /// From a security review, and what lies near it.
    #[test]
    fn hidden_in_places_easily_missed() {
        let redactor = Redactor::default();
        // an address inside an address
        let url = redactor
            .url("https://a.b/login?next=https%3A%2F%2Fa.b%2Fc%3Ftoken%3DX1%26order%3D5&n=2");
        assert!(
            !url.contains("X1") && url.contains("order=5") && url.ends_with("&n=2"),
            "{url}"
        );
        let twice = redactor.url("https://a.b/?a=%3Fb%3D%253Ftoken%253DX1");
        assert!(!twice.contains("X1"), "{twice}");
        // headers by what they are called, or by what they hold
        for (name, value) in [
            ("X-Auth", "X1"),
            ("X-Session-Id", "X1"),
            ("X-PIN", "X1"),
            ("X-JWT", "X1"),
            ("X-Till", "Bearer X1"),
            ("X-Till", "basic X1"),
            ("X-User", "id=5; password=X1"),
            ("Link", "</c?token=X1>; rel=next"),
        ] {
            assert!(
                !redactor.header(name, value).contains("X1"),
                "{name}: {value}"
            );
        }
        assert_eq!(redactor.header(":authority", "a.b"), "a.b");
        // whole texts: nothing of X1 may stay, all of 5.50 must
        for text in [
            "--b\r\nContent-Disposition: form-data; name=\"user[password]\"\r\n\r\nX1\r\n--b\r\nContent-Disposition: form-data; name=total\r\n\r\n5.50\r\n--b--",
            "--b\r\ncontent-disposition: form-data; filename=\"a\"; name=pin\r\n\r\nX1 X1\r\nX1\r\n--b\r\nContent-Disposition: form-data; name=\"d\"\r\n\r\n{\"pin\":\"X1\",\"t\":5.50}\r\n--b--",
            "{\"pin\":\"X1\",\"t\":5.50}\n{\"card\":{\"pan\":[\"X1\"]}}\n",
            "cb({\"pin\":[\"X1\",{\"a\":\"]X1\"}],\"t\":5.50})",
            "cb({\"pin\":{\"a\":\"X1\"}, \"t\":5.50})",
            "total: 5.50\npassword: X1 X1, X1; X1\nend",
            "{\"receipt\":\"TOTAL 5.50\\nPIN: X1\"}",
            "{\"next\":\"/c?token=X1&t=5.50\"}",
            "{\"form\":\"password=X1&t=5.50\"}",
            "{\"a\":\"Authorization: Bearer X1\",\"t\":5.50}",
            "card%5Bcvv%5D=X1&t=5.50",
            "t 5.50 pass%77ord%3DX1",
        ] {
            let clean = redactor.body(text, "");
            assert!(
                !clean.contains("X1") && clean.contains("5.50"),
                "{text}\n{clean}"
            );
        }
        let form = redactor.body("PASSWORD=X1&t=5.50", "Application/X-WWW-Form-Urlencoded");
        assert_eq!(form, "PASSWORD=[redacted]&t=5.50");
        // wrapped without end: no crash, nothing shown
        let deep = format!("https://a.b/?a=%{}3Dtoken=X1", "25".repeat(20_000));
        assert!(!redactor.url(&deep).contains("X1"));
        assert!(redactor.body(&"[".repeat(100_000), "").len() == 100_000);
    }

    #[test]
    fn an_event_line_keeps_what_follows() {
        let line = Redactor::default().line("navigation url=https://a.b/?token=X1&n=1 status=200");
        assert_eq!(
            line,
            "navigation url=https://a.b/?token=[redacted]&n=1 status=200"
        );
    }

    /// From a security review: an address in an event line is as telling as one in an entry.
    #[test]
    fn an_event_line_hides_all_an_address_can_hold() {
        for (line, clean) in [
            (
                "navigation started url=https://me:X1@a.b/c",
                "navigation started url=https://[redacted]@a.b/c",
            ),
            (
                "start settings={ start_url: \"https://me:X1@a.b/?token=X1\", monitor: 0 }",
                "start settings={ start_url: \"https://[redacted]@a.b/?token=[redacted]\", monitor: 0 }",
            ),
            ("total 100% of 5.50  ok\ttab", "total 100% of 5.50  ok\ttab"),
        ] {
            assert_eq!(Redactor::default().line(line), clean);
        }
        for text in [
            "uncaught Error: cannot load https://me:X1@a.b/c and wss://u:X1@a.b at 5.50",
            "<a href=\"https://me:X1@a.b\">5.50</a><b>me@a.b</b>",
            "{\"a\":\"see https://a.b/ and https://me:X1@a.b/\",\"t\":5.50}",
            "see https://a.b/in?next=%2Fd%3Ftoken%3DX%2526X1 5.50",
        ] {
            let clean = body(text);
            assert!(!clean.contains("X1") && clean.contains("5.50"), "{clean}");
        }
        assert_eq!(
            body("<b>https://a.b/x</b> me@a.b"),
            "<b>https://a.b/x</b> me@a.b"
        );
        for line in [
            "navigation started url=https://a.b/in?next=https%3A%2F%2Fa.b%2Fc%3Ftoken%3DX1&n=2 status=200",
            "page error /c?next=%2Fd%3Ftoken%3DX1&n=2 status=200",
        ] {
            let clean = Redactor::default().line(line);
            assert!(
                !clean.contains("X1") && clean.ends_with("n=2 status=200"),
                "{clean}"
            );
        }
    }

    #[test]
    fn forms() {
        let clean = Redactor::default().body(
            "card%5Bcvv%5D=X1&total=185.50&card.pin=X1&data=%7B%22password%22%3A%22X1%22%2C%22change%22%3A14.50%7D&note=100%25",
            "application/x-www-form-urlencoded; charset=UTF-8",
        );
        assert!(!clean.contains("X1"), "{clean}");
        assert!(
            clean.contains("total=185.50")
                && clean.contains("14.50")
                && clean.contains("note=100%25"),
            "{clean}"
        );
    }

    #[test]
    fn addresses() {
        let redactor = Redactor::default();
        for (url, clean) in [
            (
                "https://a.b/c?token=X1&order=5#id_token=X1",
                "https://a.b/c?token=[redacted]&order=5#id_token=[redacted]",
            ),
            ("https://me:X1@a.b/c", "https://[redacted]@a.b/c"),
            ("https://a.b/c?token=&q", "https://a.b/c?token=&q"),
            ("/pay?api_key=X1", "/pay?api_key=[redacted]"),
        ] {
            assert_eq!(redactor.url(url), clean);
        }
    }

    #[test]
    fn headers_and_added_names() {
        let redactor = Redactor::new(&["X-Till".into()], &["loyalty_id".into()]);
        for name in [
            "Cookie",
            "set-cookie",
            "Authorization",
            "X-Device-Token",
            "x-api-key",
            "X-CLIENT-SECRET",
            "x-till",
        ] {
            assert_eq!(redactor.header(name, "X1"), HIDDEN, "{name}");
        }
        assert_eq!(
            redactor.header("Referer", "https://a.b/?token=X1"),
            "https://a.b/?token=[redacted]"
        );
        assert_eq!(redactor.header("Content-Type", "text/html"), "text/html");
        assert_eq!(
            redactor.body(r#"{"loyaltyId":"X1"}"#, ""),
            r#"{"loyaltyId":"[redacted]"}"#
        );
    }

    #[test]
    fn card_numbers_under_any_name() {
        let redactor = Redactor::default();
        for text in [
            r#"{"ccNumber":"X1","t":5.50}"#,
            r#"{"card_no":"X1","t":5.50}"#,
            r#"{"cvv2":"X1","securityCode":"X1","track2":"X1","t":5.50}"#,
            r#"{"card":{"number":"4111111111111111"},"t":5.50}"#,
            r#"{"number":4111111111111111,"t":5.50}"#,
            r#"{"receipt":"CARD 4111 1111 1111 1111\nTOTAL 5.50"}"#,
            "n=4111+1111+1111+1111&t=5.50",
            "n=5555-5555-5555-4444&t=5.50",
            "<n>378282246310005</n><t>5.50</t>",
            "paid 2 4111111111111111 5.50",
            "No.4111111111111111. Total 5.50",
            "paid 2 3782 822463 10005 5.50",
        ] {
            let clean = redactor.body(text, "");
            assert!(!clean.contains("X1") && clean.contains("5.50"), "{clean}");
            for part in ["4111", "5555", "4444", "3782", "10005"] {
                assert!(!clean.contains(part), "{text}\n{clean}");
            }
        }
        let url = redactor.url("https://a.b/pay/4111111111111111?n=4111111111111111&t=5.50");
        assert!(!url.contains("4111") && url.ends_with("&t=5.50"), "{url}");
        assert!(
            !redactor
                .line("page error card 4111111111111111")
                .contains("4111")
        );
        // Barcodes, times, order numbers, long fractions, masked cards: part of the proof.
        for kept in [
            r#"{"barcode":"4006381333931","at":1798435159000,"order":"2026122900001234"}"#,
            r#"{"ref":4111111111111112,"rate":0.4111111111111111,"id":"a4111111111111111"}"#,
            "4111 1111 1111 1112 and 1234 5678 9012 3456",
            "CARD ************1111 TOTAL 5.50",
            "4111 1111 1111 1111 5.50 2026-12-29 10:20:30"
                .split_at(20)
                .1,
        ] {
            assert_eq!(redactor.body(kept, ""), kept);
        }
    }

    #[test]
    fn session_ids_of_a_sign_in_but_not_of_a_till() {
        let text = "JSESSIONID=X1&ASP.NET_SessionId=X1&userSessionId=X1&session_key=X1&pos_session_id=8&till-session-id=9";
        assert_eq!(
            body(text),
            "JSESSIONID=[redacted]&ASP.NET_SessionId=[redacted]&userSessionId=[redacted]&session_key=[redacted]&pos_session_id=8&till-session-id=9"
        );
    }

    /// Texts that only look like a form, because there is a `=` somewhere in them.
    #[test]
    fn what_only_looks_like_a_form() {
        for text in [
            r#"42["login",{"password":"X1","next":"/a?b=2","t":5.50}]"#,
            r#"cb({"password":"X1","sum":"a=b","t":5.50})"#,
            r#"cb({"t":5.50,"q":"a=b","pin":"X1&c=d"})"#,
            r#"x=1;{"pin":"X1","t":5.50}"#,
        ] {
            for mime in ["", "application/x-www-form-urlencoded"] {
                let clean = Redactor::default().body(text, mime);
                assert!(!clean.contains("X1"), "{text}\n{clean}");
                assert!(clean.contains("5.50"), "{text}\n{clean}");
            }
        }
    }

    #[test]
    fn all_parts_of_an_address() {
        let redactor = Redactor::default();
        for (url, clean) in [
            (
                "https://a.b/c;jsessionid=X1?order=5",
                "https://a.b/c;jsessionid=[redacted]?order=5",
            ),
            (
                "https://a.b/c;token=X1;n=2/d?order=5",
                "https://a.b/c;token=[redacted];n=2/d?order=5",
            ),
            ("https://a.b/c;v=1/d?q", "https://a.b/c;v=1/d?q"),
        ] {
            assert_eq!(redactor.url(url), clean);
        }
        for url in [
            r#"https://a.b/c?{"password":"X1","t":5.50}"#,
            r#"https://a.b/c?{"password":"X1&b=X1","t":5.50}"#,
            "https://a.b/c?%7B%22password%22%3A%22X=X1%22%2C%22t%22%3A5.50%7D",
            "https://a.b/c?t=5.50&%7B%22pin%22%3A%22X1%22%7D",
        ] {
            let clean = redactor.url(url);
            assert!(!clean.contains("X1") && clean.contains("5.50"), "{clean}");
        }
    }

    #[test]
    fn card_numbers_in_other_groups() {
        // Made up, with the right beginning and check digit.
        let mut long = "621234567890123456".to_owned();
        let last = ('0'..='9').find(|last| is_card(&format!("{long}{last}")));
        long.extend(last);
        assert_eq!(long.len(), 19);
        let (four, six) = (
            [
                &long[..4],
                &long[4..8],
                &long[8..12],
                &long[12..16],
                &long[16..],
            ]
            .join(" "),
            [&long[..6], &long[6..]].join(" "),
        );
        for card in [
            &long,
            &four,
            &six,
            "41111111 11111111",
            "4111-1111-1111-1111",
        ] {
            let text = format!("paid 5.50 with {card} at 10:20");
            assert_eq!(body(&text), format!("paid 5.50 with {HIDDEN} at 10:20"));
        }
    }

    #[test]
    fn secret_names_with_marks_in_them() {
        let redactor = Redactor::default();
        for form in [
            "loginForm:password=X1%26X1&t=5.50",
            "loginForm:password=X1,X1&t=5.50",
            "a:user[password]=X1&t=5.50",
            "user['password']=X1,X1&t=5.50",
            "card[cvv]=X1&a:b=2&t=5.50",
            "a,pin=X1&t=5.50",
            "loginForm%3Apassword=X1%26X1&t=5.50",
            "pin:X1=&t=5.50",
        ] {
            for clean in [
                redactor.body(form, ""),
                redactor.body(form, "application/x-www-form-urlencoded"),
                redactor.url(&format!("https://a.b/c?{form}")),
                redactor.body(&format!("sent {form}"), ""),
            ] {
                assert!(!clean.contains("X1"), "{form}\n{clean}");
            }
            let url = redactor.url(&format!("https://a.b/c?{form}"));
            assert!(url.ends_with("&t=5.50"), "{url}");
        }
        let kept = "form:total=5.50&items[0]:name=a&note=a:b";
        assert_eq!(redactor.body(kept, ""), kept);
        assert_eq!(redactor.url(&format!("/c?{kept}")), format!("/c?{kept}"));
    }

    /// Every way to name a secret, in every wrapping: the secret goes, the sale stays.
    #[test]
    fn every_name_in_every_wrapping() {
        let coded = |text: &str| -> String {
            let code = |b: u8| match b.is_ascii_alphanumeric() {
                true => char::from(b).to_string(),
                false => format!("%{b:02X}"),
            };
            text.bytes().map(code).collect()
        };
        let redactor = Redactor::default();
        for name in [
            "password",
            "user[password]",
            "user['pin']",
            "f:g:token",
            "card.cvv",
            "JSESSIONID",
            "ccNumber",
        ] {
            for value in ["X1", "X1:X1", "X1,X1", "X1=", "X1/X1+X1"] {
                let form = format!("t=5.50&{}={}&u=7.25", coded(name), coded(value));
                let json = serde_json::json!({"t": "5.50", name: value, "u": "7.25"}).to_string();
                for text in [
                    form.clone(),
                    json.clone(),
                    format!("cb({json})"),
                    format!("42[\"a\",{json}]"),
                    format!("t=5.50&d={}&u=7.25", coded(&json)),
                    format!("t=5.50&d={}&u=7.25", coded(&form)),
                    format!("sent {form} at noon"),
                    serde_json::json!({"t": "5.50", "d": json, "u": "7.25"}).to_string(),
                    serde_json::json!({"t": "5.50", "d": format!("/c?{form}"), "u": "7.25"})
                        .to_string(),
                ] {
                    let clean = redactor.body(&text, "");
                    assert!(!clean.contains("X1"), "{text}\n{clean}");
                    assert!(
                        clean.contains("5.50") && clean.contains("7.25"),
                        "{text}\n{clean}"
                    );
                }
                let clean = redactor.url(&format!("https://a.b/c?{form}"));
                assert!(
                    !clean.contains("X1") && clean.ends_with("&u=7.25"),
                    "{clean}"
                );
            }
        }
    }

    /// `password:abc=def`: the secret goes on behind the `=`.
    #[test]
    fn a_secret_that_holds_an_equals_sign() {
        let redactor = Redactor::default();
        for pair in [
            "password:X1=X1",
            "'password':'X1=X1'",
            "password:X1%40=X1",
            "pin%3AX1=X1",
        ] {
            for clean in [
                redactor.body(&format!("t=5.50&{pair}"), ""),
                redactor.url(&format!("/c?t=5.50&{pair}")),
                redactor.line(&format!("t=5.50 url=/c?{pair}")),
            ] {
                assert!(
                    !clean.contains("X1") && clean.contains("5.50"),
                    "{pair}\n{clean}"
                );
            }
        }
    }

    /// The name stands beside the value, as something of its own.
    #[test]
    fn a_name_and_its_value_side_by_side() {
        let redactor = Redactor::new(&[], &[]);
        for (text, clean) in [
            (
                r#"{"name":"password","value":"X1"}"#,
                r#"{"name":"password","value":"[redacted]"}"#,
            ),
            (
                r#"[{"Value":"X1","Key":"api_key"},{"key":"total","value":185.50}]"#,
                r#"[{"Value":"[redacted]","Key":"api_key"},{"key":"total","value":185.50}]"#,
            ),
            (
                r#"{"field":"user[pin]","type":"text","val":1234}"#,
                r#"{"field":"user[pin]","type":"text","val":"[redacted]"}"#,
            ),
            (
                r#"{"id":"cvv","content":{"a":"X1"},"n":1}"#,
                r#"{"id":"cvv","content":"[redacted]","n":1}"#,
            ),
            (
                r#"<input type="hidden" name="access_token" value="X1 > X1">"#,
                r#"<input type="hidden" name="access_token" value="[redacted]">"#,
            ),
            (
                "<INPUT VALUE='X1' id = 'login:password'/>",
                "<INPUT VALUE='[redacted]' id = 'login:password'/>",
            ),
            (
                "<param name=pwd value=X1><b>14.50</b>",
                "<param name=pwd value=[redacted]><b>14.50</b>",
            ),
            (
                r#"<meta name="csrf-token" content="X1">"#,
                r#"<meta name="csrf-token" content="[redacted]">"#,
            ),
            (
                r#"<add key="apiKey">X1</add><add key="change">14.50</add>"#,
                r#"<add key="apiKey">[redacted]</add><add key="change">14.50</add>"#,
            ),
            (
                r#"<setting name="password" type="s"> <value>X1</value></setting> 14.50"#,
                r#"<setting name="password" type="s"> <value>[redacted]</value></setting> 14.50"#,
            ),
            (
                "<a:name>pin</a:name>\n<a:value>X1</a:value><b>14.50</b>",
                "<a:name>pin</a:name>\n<a:value>[redacted]</a:value><b>14.50</b>",
            ),
            (
                r#"broken { <input name=\"password\" value=\"X1\"> 14.50"#,
                r#"broken { <input name=\"password\" value=\"[redacted]\"> 14.50"#,
            ),
        ] {
            assert_eq!(redactor.body(text, "text/plain"), clean);
        }
        let form = "f[0][name]=password&f[0][value]=X1&f[1][name]=total&f[1][value]=185.50";
        assert_eq!(
            redactor.body(form, "application/x-www-form-urlencoded"),
            form.replace("X1", HIDDEN)
        );
        let form = "value=X1&name=pin&total=185.50";
        assert_eq!(
            redactor.body(form, "application/x-www-form-urlencoded"),
            form.replace("X1", HIDDEN)
        );
        // Things that are sold, and pages without secrets, stay as they are.
        for text in [
            r#"{"name":"Secret Santa ticket","value":185.50}"#,
            r#"{"name":"Pin badge","value":20,"id":7}"#,
            r#"{"name":"total","value":"185.50"}"#,
            r#"<input name="total" value="185.50"><p class="password">Hello</p> 1 < 2 <"#,
            r#"<td id="change">14.50</td><input name="amount" value=200 disabled>"#,
        ] {
            assert_eq!(redactor.body(text, "text/html"), text);
        }
    }

    #[test]
    fn a_secret_as_one_word_of_a_name() {
        for name in [
            "user_pin",
            "userPin",
            "userPIN",
            "PINCode",
            "pinCode",
            "pincode",
            "new-otp",
            "otpCode",
            "card_cvv_code",
            "pin1",
            "user[newPin]",
            "UserPwd",
            "db_passwd",
            "pass",
            "userpass",
            "wifi_passphrase",
        ] {
            assert_eq!(
                body(&format!(r#"{{"{name}":"X1","total":185.50}}"#)),
                format!(r#"{{"{name}":"{HIDDEN}","total":185.50}}"#)
            );
        }
        let redactor = Redactor::new(&[], &[]);
        assert_eq!(redactor.header("X-User-Pin", "X1"), HIDDEN);
        assert_eq!(redactor.header("X-Shipping", "X1"), "X1");
        let text = r#"{"shippingCost":50,"spinner":1,"opinion":"x","pinned_by":"Ana","dayPass":2,"passenger":3,"compass":4,"toppings":5}"#;
        assert_eq!(body(text), text);
    }

    /// Messages that hold JSON without being JSON: Socket.IO, JSONP, a script in a page, a cut document.
    #[test]
    fn a_name_beside_its_value_in_other_texts() {
        let redactor = Redactor::new(&[], &[]);
        for text in [
            r#"42["login",{"name":"password","value":"X1"},{"name":"total","value":185.50}]"#,
            r#"42["login",{"value":"X1, X1","name":"user_pin","n":14.50}]"#,
            r#"done({"key":"api_key","n":{"a":1},"value":"X1"});"#,
            r#"done([{"id":"cvv","value":1X1},{"id":"total","value":185.50}])"#,
            r#"done({"field":"pin","data":["X1",{"b":"X1"}],"total":185.50})"#,
            "<script>var f = {name: 'password', value: 'X1'}, total = {value: 185.50};</script>",
            "var f = {name: 'pin', value: X1}, total = 185.50;",
            r#"{"rows":[{"name":"total","value":185.50},{"name":"password","value":"X1"#,
            r#"say "{\"name\":\"password\",\"value\":\"X1\",\"total\":185.50}""#,
        ] {
            let clean = redactor.body(text, "text/plain");
            assert!(!clean.contains("X1") && clean.contains(HIDDEN), "{clean}");
            assert_eq!(clean.contains("185.50"), text.contains("185.50"), "{clean}");
            assert_eq!(clean.contains("14.50"), text.contains("14.50"), "{clean}");
        }
        let line = r#"console: sent {"name":"password","value":"X1"} in 5 ms"#;
        assert_eq!(redactor.line(line), line.replace("X1", HIDDEN));
        for text in [
            r#"42["sale",{"name":"Pin badge","value":20},{"name":"total","value":185.50}]"#,
            "var shop = {name: 'Ana', value: 3}; if (id) { value = 2 }",
        ] {
            assert_eq!(redactor.body(text, "text/plain"), text);
        }
    }

    /// Braces and quotes inside a quoted text belong to it.
    #[test]
    fn braces_inside_quotes() {
        let redactor = Redactor::new(&[], &[]);
        for text in [
            r#"42[{"name":"password","hint":"a } b","value":"X1"}]"#,
            r#"42[{"value":"X1","hint":"{ { [","tags":["}","]"],"name":"password"},{"value":185.50}]"#,
            r#"42[{"name":"password","hint":"\"} don't","value":"X1 \" X1"}]"#,
            r#"42[{"name":"total","data":"{\"name\":\"password\",\"value\":\"X1 \\\" X1\"}","value":185.50}]"#,
            r#"42[{"log":["{\"a\":\"}\",\"name\":\"pin\",\"value\":\"X1\"}"],"value":185.50}]"#,
            r#"42["{\"password\":\"X1 \\\" X1\",\"total\":185.50}"]"#,
        ] {
            let clean = redactor.body(text, "text/plain");
            assert!(!clean.contains("X1") && clean.contains(HIDDEN), "{clean}");
            assert_eq!(clean.contains("185.50"), text.contains("185.50"), "{clean}");
        }
    }

    /// Time grows with the length, not with its square: a sale must not wait behind a strange text.
    #[test]
    fn deep_and_broken_texts_are_quick() {
        let redactor = Redactor::new(&[], &[]);
        for part in [
            r#"{"data":"#,
            r#"{"data":["#,
            "[",
            "{",
            "{name:\"",
            "{name:'",
            "{\"",
            "{value:\\\"",
            "}",
            "password ",
            "<a b=\"",
        ] {
            let text = format!("x{}", part.repeat(200_000 / part.len()));
            let started = std::time::Instant::now();
            redactor.body(&text, "text/plain");
            assert!(
                started.elapsed().as_secs() < 3,
                "{part}: {:?}",
                started.elapsed()
            );
        }
    }

    #[test]
    fn a_name_beside_its_value_in_odd_texts() {
        let redactor = Redactor::new(&[], &[]);
        for text in [
            r#"x {"name"=>"password", "value"=>"X1"} {"value"=>185.50}"#,
            r#"x {"name"="password","value"="X1"} 185.50"#,
            "x { value: X1, name: password } 185.50",
            "x {name: password , value: X1} 185.50",
            "x {name: 'password', note: ' , value: X1, total: 185.50}",
            r#"x {"name":"password","tags":[1,"value":["X1"]} 185.50"#,
            r#"x {"name":"password","tags":["a","value":"X1"} 185.50"#,
            r#"x {"value":"X1","tags":[1,"name":"password"} 185.50"#,
        ] {
            let clean = redactor.body(text, "text/plain");
            assert!(!clean.contains("X1") && clean.contains(HIDDEN), "{clean}");
            assert!(clean.contains("185.50"), "{clean}");
        }
    }

    /// A quote that never closes: a bracket behind it can be a part of the secret.
    #[test]
    fn a_cut_value_with_brackets_in_it() {
        let redactor = Redactor::new(&[], &[]);
        for text in [
            r#"x 185.50 {"name":"password","value":{"a":"X1}X1"#,
            r#"x 185.50 {"name":"password","value":["X1]X1"#,
            r#"x 185.50 {"name":"password","value":{"value":"X1}X1, X1"#,
            r#"x 185.50 {"name":"password","value":[{"b":["X1]}] X1"#,
            r#"x 185.50 {"name":"password","value":"X1}X1"#,
        ] {
            let clean = redactor.body(text, "text/plain");
            assert!(!clean.contains("X1") && clean.contains(HIDDEN), "{clean}");
            assert!(clean.contains("185.50"), "{clean}");
        }
    }
}
