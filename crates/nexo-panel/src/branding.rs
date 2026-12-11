//! Individuelles Erscheinungsbild (White-Label) für Betreiber.
//!
//! Betreiber gestalten Name, Logo, Farben, Form, Login-Seite, Links und optional eigenes CSS.
//! Das Design wird serverseitig in `index.html` eingesetzt (kein Aufblitzen der Standardfarben).
//! Der Hinweis „Powered by NexoraGamePanel“ lässt sich ausblenden.
//!
//! Stil-Optionen (Karten, Buttons, Kopfleiste, Hintergrund …) landen als `data-*`-Attribute auf
//! `<html>`; die passenden Regeln stehen in `web/src/index.css`. So bleibt die Logik an einer Stelle
//! und das Panel zeichnet schon beim ersten Laden im richtigen Stil.

use crate::{
    auth::AdminUser,
    error::{bad, ApiError, ApiResult},
    state::AppState,
};
use axum::{
    body::Bytes,
    extract::{Path, State},
    http::{header, HeaderValue, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::{get, post, put},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

const MAX_CSS: usize = 20_000;

/// Farbtokens der Oberfläche (entsprechen den CSS-Variablen `--color-*`).
pub const COLOR_KEYS: &[&str] = &["bg", "surface", "surface-2", "line", "fg", "muted", "accent", "ok", "warn", "bad"];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Link {
    pub label: String,
    pub url: String,
}

/// Eigener Menüpunkt in der Navigation (z. B. Support, Discord, Shop).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct NavLink {
    pub label: String,
    pub url: String,
    #[serde(default = "default_nav_icon")]
    pub icon: String,
}

fn default_nav_icon() -> String {
    "link".into()
}

/// Erlaubte Symbole für eigene Menüpunkte (gleiche Namen wie im Frontend).
pub const NAV_ICONS: &[&str] = &["link", "life-buoy", "message-circle", "shopping-cart", "book-open", "globe", "mail", "headphones", "credit-card", "file-text", "users", "megaphone", "server", "gamepad"];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub name: String,
    pub tagline: String,
    /// dark | light
    pub theme: String,
    /// Name der gewählten Vorlage (nur zur Anzeige in der Oberfläche).
    pub preset: String,
    pub colors: BTreeMap<String, String>,
    /// none | small | medium | large
    pub radius: String,
    /// system | rounded | serif | mono
    pub font: String,
    pub login_title: String,
    pub login_text: String,
    /// gradient | image | plain
    pub login_background: String,
    pub links: Vec<Link>,
    pub custom_css: String,
    pub hide_powered_by: bool,
    /// Nur das Logo zeigen (für Logos, die den Namen bereits enthalten).
    pub logo_only: bool,
    /// Höhe des Logos in Seitenleiste/Kopfzeile in Pixeln (20–64).
    pub logo_height: u16,
    /// sidebar | topbar
    pub layout: String,
    /// normal | compact (kompakt = alles etwas kleiner, mehr auf einen Blick)
    pub density: String,
    /// Standardsprache: de | en | leer = Browser-Sprache (jeder kann selbst umschalten).
    pub language: String,
    /// Benutzer dürfen zwischen hell und dunkel wechseln.
    pub theme_switch: bool,
    /// Eigene Menüpunkte.
    pub nav_links: Vec<NavLink>,
    /// Begrüßung auf der Startseite („Meine Server“), leer = keine.
    pub welcome_title: String,
    pub welcome_text: String,
    /// bordered | flat | elevated | glass
    pub card_style: String,
    /// solid | gradient | soft | outline
    pub button_style: String,
    /// default | pill
    pub button_shape: String,
    /// surface | accent | gradient | transparent (Seitenleiste bzw. Kopfleiste)
    pub header_style: String,
    /// soft | solid | line (aktiver Menüpunkt)
    pub nav_style: String,
    /// plain | gradient | grid | dots | image (Hintergrund des ganzen Panels)
    pub app_background: String,
    /// Abdunkeln eines Hintergrundbilds in Prozent (0–90).
    pub background_dim: u8,
    /// Zweite Akzentfarbe für Verläufe; leer = automatisch aus der Akzentfarbe.
    pub accent2: String,
    /// small | normal | large
    pub font_size: String,
    /// Schrift der Überschriften; leer = wie `font`.
    pub heading_font: String,
    /// Animationen und Hover-Effekte.
    pub motion: bool,
    /// Startseite der Kunden (nicht öffentlich – nur über `/api/home`).
    pub home: Home,
}

/// Startseite der Kunden: Bausteine über und unter der Serverliste.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Home {
    pub blocks_top: Vec<crate::routes::cms::Block>,
    pub blocks_bottom: Vec<crate::routes::cms::Block>,
    /// Serverliste anzeigen (für Admins immer).
    pub server_list: bool,
    /// grid | list
    pub server_view: String,
    /// Überschrift über der Serverliste; leer = „Meine Server“.
    pub title: String,
}

impl Default for Home {
    fn default() -> Self {
        Self { blocks_top: Vec::new(), blocks_bottom: Vec::new(), server_list: true, server_view: "list".into(), title: String::new() }
    }
}

/// Höchstens so viele Bausteine je Bereich der Startseite.
const MAX_HOME_BLOCKS: usize = 20;

/// Neutrale Farben für die umschaltbare zweite Variante (hell bzw. dunkel).
pub fn alt_palette(theme: &str, accent: &str) -> Vec<(&'static str, String)> {
    let base: &[(&str, &str)] = if theme == "light" {
        &[("bg", "#f6f7fb"), ("surface", "#ffffff"), ("surface-2", "#eef0f6"), ("line", "#dfe3ec"), ("fg", "#141824"), ("muted", "#5f6880"), ("ok", "#059669"), ("warn", "#d97706"), ("bad", "#dc2626")]
    } else {
        &[("bg", "#0c0d10"), ("surface", "#131418"), ("surface-2", "#1a1c21"), ("line", "#24262d"), ("fg", "#ececef"), ("muted", "#8b8d98"), ("ok", "#3ecf8e"), ("warn", "#f5a524"), ("bad", "#f05252")]
    };
    let mut out: Vec<(&'static str, String)> = base.iter().map(|(k, v)| (*k, v.to_string())).collect();
    out.push(("accent", accent.to_string()));
    out
}

fn colors(list: &[(&str, &str)]) -> BTreeMap<String, String> {
    list.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

/// Standard-Design „Graphit“ (ab 0.2.3): ruhiges Dunkelgrau, Violett nur als Akzent.
pub fn default_colors() -> BTreeMap<String, String> {
    colors(&[
        ("bg", "#0c0d10"),
        ("surface", "#131418"),
        ("surface-2", "#1a1c21"),
        ("line", "#24262d"),
        ("fg", "#ececef"),
        ("muted", "#8b8d98"),
        ("accent", "#8b5cf6"),
        ("ok", "#3ecf8e"),
        ("warn", "#f5a524"),
        ("bad", "#f05252"),
    ])
}

/// Standard-Design „Nexora“ (0.1.13–0.2.2): dunkles Violett-Schwarz mit dem Violett aus dem Logo.
fn nexora_colors() -> BTreeMap<String, String> {
    colors(&[
        ("bg", "#0b0a12"),
        ("surface", "#13111d"),
        ("surface-2", "#1b1828"),
        ("line", "#2b2640"),
        ("fg", "#efeaf8"),
        ("muted", "#9b94b0"),
        ("accent", "#a855f7"),
        ("ok", "#4ade80"),
        ("warn", "#fbbf24"),
        ("bad", "#f87171"),
    ])
}

/// Standard-Design „Schmiede“ (0.1.11–0.1.12).
fn forge_colors() -> BTreeMap<String, String> {
    colors(&[
        ("bg", "#0e0d0c"),
        ("surface", "#171513"),
        ("surface-2", "#201d1a"),
        ("line", "#302b26"),
        ("fg", "#f1ece6"),
        ("muted", "#9d948b"),
        ("accent", "#ff7a1a"),
        ("ok", "#4ade80"),
        ("warn", "#fbbf24"),
        ("bad", "#f87171"),
    ])
}

/// Früheres Standard-Design (bis 0.1.10) – wer es unverändert nutzt, bekommt das neue.
fn old_default_colors() -> BTreeMap<String, String> {
    colors(&[
        ("bg", "#0a0d14"),
        ("surface", "#111623"),
        ("surface-2", "#171d2c"),
        ("line", "#232a3b"),
        ("fg", "#e6e9f0"),
        ("muted", "#8b93a7"),
        ("accent", "#6d8bff"),
        ("ok", "#34d399"),
        ("warn", "#fbbf24"),
        ("bad", "#f87171"),
    ])
}

impl Settings {
    /// Unverändertes altes Standard-Design → neues Standard-Design. Eigene Farben bleiben.
    pub fn upgrade_default(mut self) -> Self {
        // Produkt heißt jetzt NexoraGamePanel – wer den alten Standardnamen nie geändert hat, bekommt den neuen.
        if self.name == "NexoForge" {
            self.name = "NexoraGamePanel".into();
        }
        // Nie angepasste frühere Standard-Designs → aktueller Standard „Graphit“. Eigene Farben bleiben.
        let untouched = (self.preset == "nexo" && self.colors == old_default_colors())
            || (self.preset == "forge" && self.colors == forge_colors())
            || (self.preset == "nexora" && self.colors == nexora_colors());
        if untouched && self.theme == "dark" {
            self.preset = "graphit".into();
            self.colors = default_colors();
            if matches!(self.radius.as_str(), "small" | "medium") {
                self.radius = "medium".into();
            }
            if self.font == "system" {
                self.font = "inter".into();
            }
        }
        self
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            name: "NexoraGamePanel".into(),
            tagline: "Gameserver-Panel".into(),
            theme: "dark".into(),
            preset: "graphit".into(),
            colors: default_colors(),
            radius: "medium".into(),
            font: "inter".into(),
            login_title: "Anmelden".into(),
            login_text: "Verwalte deine Gameserver.".into(),
            login_background: "gradient".into(),
            links: Vec::new(),
            custom_css: String::new(),
            hide_powered_by: false,
            logo_only: false,
            logo_height: 32,
            layout: "sidebar".into(),
            density: "normal".into(),
            language: String::new(),
            theme_switch: false,
            nav_links: Vec::new(),
            welcome_title: String::new(),
            welcome_text: String::new(),
            card_style: "bordered".into(),
            button_style: "solid".into(),
            button_shape: "default".into(),
            header_style: "surface".into(),
            nav_style: "soft".into(),
            app_background: "plain".into(),
            background_dim: 60,
            accent2: String::new(),
            font_size: "normal".into(),
            heading_font: String::new(),
            motion: true,
            home: Home::default(),
        }
    }
}

fn valid_hex(c: &str) -> bool {
    c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|x| x.is_ascii_hexdigit())
}

fn rgb(hex: &str) -> (f64, f64, f64) {
    let p = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or(0) as f64;
    (p(1), p(3), p(5))
}

fn to_hex((r, g, b): (f64, f64, f64)) -> String {
    format!("#{:02x}{:02x}{:02x}", r.round().clamp(0.0, 255.0) as u8, g.round().clamp(0.0, 255.0) as u8, b.round().clamp(0.0, 255.0) as u8)
}

/// Relative Leuchtdichte nach WCAG.
fn luminance(hex: &str) -> f64 {
    let lin = |c: f64| {
        let c = c / 255.0;
        if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    let (r, g, b) = rgb(hex);
    0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
}

/// Lesbare Schriftfarbe auf der Akzentfarbe (schwarz oder weiß).
pub fn on_color(hex: &str) -> &'static str {
    if luminance(hex) > 0.3 { "#0b0d12" } else { "#ffffff" }
}

fn font_stack(font: &str) -> &'static str {
    match font {
        // Mit dem Panel ausgeliefert (web/public/fonts), keine Verbindung zu fremden Servern.
        "inter" => r#"Inter,ui-sans-serif,system-ui,-apple-system,"Segoe UI",Roboto,"Helvetica Neue",Arial,sans-serif"#,
        "rounded" => r#"ui-rounded,"SF Pro Rounded","Nunito","Varela Round",system-ui,sans-serif"#,
        "serif" => r#"ui-serif,Georgia,Cambria,"Times New Roman",serif"#,
        "mono" => r#"ui-monospace,SFMono-Regular,Menlo,Consolas,monospace"#,
        _ => r#"ui-sans-serif,system-ui,-apple-system,"Segoe UI",Roboto,"Helvetica Neue",Arial,sans-serif"#,
    }
}

/// Zweite Verlaufsfarbe: Akzent um 40° im Farbkreis gedreht (gleiche Logik wie im Frontend).
pub fn shifted_color(hex: &str) -> String {
    let (r, g, b) = rgb(hex);
    let (r, g, b) = (r / 255.0, g / 255.0, b / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) / 2.0;
    let d = max - min;
    let (mut h, s) = if d == 0.0 {
        (0.0, 0.0)
    } else {
        let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
        let h = if max == r { ((g - b) / d).rem_euclid(6.0) } else if max == g { (b - r) / d + 2.0 } else { (r - g) / d + 4.0 };
        (h * 60.0, s)
    };
    h = (h + 40.0) % 360.0;
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r1, g1, b1) = match (h / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    to_hex(((r1 + m) * 255.0, (g1 + m) * 255.0, (b1 + m) * 255.0))
}

/// Akzentfarbe für Hover: etwas dunkler (bzw. heller bei sehr dunklem Akzent).
pub fn strong_color(hex: &str) -> String {
    let (r, g, b) = rgb(hex);
    let f = if luminance(hex) < 0.08 { 1.25 } else { 0.85 };
    to_hex((r * f, g * f, b * f))
}

impl Settings {
    /// Prüft und normalisiert Eingaben aus der Oberfläche.
    pub fn validate(mut self) -> ApiResult<Self> {
        self.name = self.name.trim().to_string();
        if self.name.is_empty() || self.name.chars().count() > 40 {
            return Err(bad("Name: 1–40 Zeichen"));
        }
        if self.tagline.chars().count() > 80 || self.login_title.chars().count() > 80 || self.login_text.chars().count() > 300 {
            return Err(bad("Slogan/Login-Texte zu lang"));
        }
        if !matches!(self.theme.as_str(), "dark" | "light") {
            return Err(bad("Theme muss dark oder light sein"));
        }
        if !matches!(self.radius.as_str(), "none" | "small" | "medium" | "large") {
            return Err(bad("ungültige Eckenrundung"));
        }
        if !matches!(self.font.as_str(), "inter" | "system" | "rounded" | "serif" | "mono") {
            return Err(bad("ungültige Schriftart"));
        }
        if !matches!(self.login_background.as_str(), "gradient" | "image" | "plain") {
            return Err(bad("ungültiger Login-Hintergrund"));
        }
        let mut colors = default_colors();
        for (k, v) in &self.colors {
            if !COLOR_KEYS.contains(&k.as_str()) {
                return Err(bad(format!("unbekannte Farbe {k}")));
            }
            if !valid_hex(v) {
                return Err(bad(format!("Farbe {k} muss im Format #RRGGBB sein")));
            }
            colors.insert(k.clone(), v.to_lowercase());
        }
        self.colors = colors;
        if self.links.len() > 8 {
            return Err(bad("maximal 8 Links"));
        }
        for l in &mut self.links {
            l.label = l.label.trim().to_string();
            l.url = l.url.trim().to_string();
            if l.label.is_empty() || l.label.chars().count() > 40 {
                return Err(bad("Link-Text: 1–40 Zeichen"));
            }
            if !(l.url.starts_with("https://") || l.url.starts_with("http://") || l.url.starts_with("mailto:")) || l.url.len() > 500 {
                return Err(bad(format!("Link „{}“: Adresse muss mit https://, http:// oder mailto: beginnen", l.label)));
            }
        }
        if !(20..=64).contains(&self.logo_height) {
            return Err(bad("Logo-Höhe: 20–64 Pixel"));
        }
        if !matches!(self.layout.as_str(), "sidebar" | "topbar") {
            return Err(bad("Aufbau: sidebar oder topbar"));
        }
        if !matches!(self.density.as_str(), "normal" | "compact") {
            return Err(bad("Darstellung: normal oder compact"));
        }
        if !matches!(self.language.as_str(), "" | "de" | "en") {
            return Err(bad("Sprache: de, en oder leer (automatisch)"));
        }
        if self.nav_links.len() > 8 {
            return Err(bad("maximal 8 eigene Menüpunkte"));
        }
        for l in &mut self.nav_links {
            l.label = l.label.trim().to_string();
            l.url = l.url.trim().to_string();
            if l.label.is_empty() || l.label.chars().count() > 30 {
                return Err(bad("Menüpunkt: Text 1–30 Zeichen"));
            }
            if !(l.url.starts_with("https://") || l.url.starts_with("http://") || l.url.starts_with("mailto:")) || l.url.len() > 500 {
                return Err(bad(format!("Menüpunkt „{}“: Adresse muss mit https://, http:// oder mailto: beginnen", l.label)));
            }
            if !NAV_ICONS.contains(&l.icon.as_str()) {
                l.icon = default_nav_icon();
            }
        }
        self.welcome_title = self.welcome_title.trim().to_string();
        self.welcome_text = self.welcome_text.trim().to_string();
        if self.welcome_title.chars().count() > 80 || self.welcome_text.chars().count() > 1000 {
            return Err(bad("Begrüßung: Titel bis 80, Text bis 1000 Zeichen"));
        }
        if self.custom_css.len() > MAX_CSS {
            return Err(bad("Eigenes CSS: maximal 20 000 Zeichen"));
        }
        // Verhindert das Ausbrechen aus dem <style>-Block beim Einsetzen in die Seite.
        if self.custom_css.contains("</") {
            return Err(bad("Eigenes CSS darf „</“ nicht enthalten"));
        }
        self.preset = self.preset.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(32).collect();
        let one_of = |v: &str, allowed: &[&str], what: &str| if allowed.contains(&v) { Ok(()) } else { Err(bad(format!("{what}: ungültiger Wert „{v}“"))) };
        one_of(&self.card_style, &["bordered", "flat", "elevated", "glass"], "Kartenstil")?;
        one_of(&self.button_style, &["solid", "gradient", "soft", "outline"], "Button-Stil")?;
        one_of(&self.button_shape, &["default", "pill"], "Button-Form")?;
        one_of(&self.header_style, &["surface", "accent", "gradient", "transparent"], "Menü-Stil")?;
        one_of(&self.nav_style, &["soft", "solid", "line"], "Aktiver Menüpunkt")?;
        one_of(&self.app_background, &["plain", "gradient", "grid", "dots", "image"], "Hintergrund")?;
        one_of(&self.font_size, &["small", "normal", "large"], "Schriftgröße")?;
        one_of(&self.heading_font, &["", "inter", "system", "rounded", "serif", "mono"], "Überschriften-Schrift")?;
        if self.background_dim > 90 {
            return Err(bad("Abdunkeln: 0–90 %"));
        }
        self.accent2 = self.accent2.trim().to_lowercase();
        if !self.accent2.is_empty() && !valid_hex(&self.accent2) {
            return Err(bad("Zweite Akzentfarbe muss im Format #RRGGBB sein"));
        }
        let h = &mut self.home;
        if h.blocks_top.len() > MAX_HOME_BLOCKS || h.blocks_bottom.len() > MAX_HOME_BLOCKS {
            return Err(bad(format!("Startseite: höchstens {MAX_HOME_BLOCKS} Bausteine je Bereich")));
        }
        one_of(&h.server_view, &["grid", "list"], "Serveransicht")?;
        h.title = h.title.trim().to_string();
        if h.title.chars().count() > 80 {
            return Err(bad("Überschrift der Serverliste: bis 80 Zeichen"));
        }
        Ok(self)
    }

    /// Bausteine der Startseite prüfen (Bilder müssen in der Mediathek der Seiten liegen).
    pub fn validate_home(mut self, assets: &[uuid::Uuid]) -> ApiResult<Self> {
        self.home.blocks_top = crate::routes::cms::validate_blocks(std::mem::take(&mut self.home.blocks_top), assets)?;
        self.home.blocks_bottom = crate::routes::cms::validate_blocks(std::mem::take(&mut self.home.blocks_bottom), assets)?;
        Ok(self)
    }

    /// `data-*`-Attribute für `<html>` (Stil-Optionen, Regeln in index.css).
    pub fn html_attrs(&self) -> String {
        format!(
            r#" data-card="{}" data-buttons="{}" data-shape="{}" data-header="{}" data-nav="{}" data-bg="{}" data-motion="{}" data-tone="{}""#,
            self.card_style,
            self.button_style,
            self.button_shape,
            self.header_style,
            self.nav_style,
            self.app_background,
            if self.motion { "on" } else { "off" },
            if self.theme == "light" { "light" } else { "dark" }
        )
    }

    /// CSS-Variablen für `:root` (Farben, Rundung, Schrift).
    pub fn css_vars(&self) -> String {
        let mut out = String::from(":root{");
        for k in COLOR_KEYS {
            if let Some(v) = self.colors.get(*k) {
                out.push_str(&format!("--color-{k}:{v};"));
            }
        }
        let accent = self.colors.get("accent").cloned().unwrap_or_else(|| "#a855f7".into());
        out.push_str(&format!("--color-accent-strong:{};--color-on-accent:{};", strong_color(&accent), on_color(&accent)));
        let (sm, md, lg, xl, xxl) = match self.radius.as_str() {
            "none" => ("0px", "0px", "0px", "0px", "0px"),
            "small" => ("0.125rem", "0.25rem", "0.3rem", "0.4rem", "0.5rem"),
            "large" => ("0.375rem", "0.6rem", "0.85rem", "1.1rem", "1.5rem"),
            _ => ("0.25rem", "0.375rem", "0.5rem", "0.75rem", "1rem"),
        };
        out.push_str(&format!("--radius-sm:{sm};--radius-md:{md};--radius-lg:{lg};--radius-xl:{xl};--radius-2xl:{xxl};"));
        let font = font_stack(&self.font);
        let heading = if self.heading_font.is_empty() { font } else { font_stack(&self.heading_font) };
        let accent2 = if valid_hex(&self.accent2) { self.accent2.clone() } else { shifted_color(&accent) };
        out.push_str(&format!(
            "--font-sans:{font};--font-heading:{heading};--color-accent-2:{accent2};--bg-dim:{};color-scheme:{};}}",
            f64::from(self.background_dim.min(90)) / 100.0,
            if self.theme == "light" { "light" } else { "dark" }
        ));
        // Umschaltbar: die jeweils andere Variante mit neutralen Farben und gleicher Akzentfarbe.
        if self.theme_switch {
            let alt = if self.theme == "light" { "dark" } else { "light" };
            out.push_str(&format!(":root[data-theme=\"{alt}\"]{{"));
            for (k, v) in alt_palette(alt, &accent) {
                out.push_str(&format!("--color-{k}:{v};"));
            }
            out.push_str(&format!("color-scheme:{alt};}}"));
        }
        // Alles in rem → die Grundschrift skaliert die ganze Oberfläche gleichmäßig (kompakt = 2 px kleiner).
        let base: u8 = match self.font_size.as_str() {
            "small" => 15,
            "large" => 17,
            _ => 16,
        };
        let size = if self.density == "compact" { base - 2 } else { base };
        if size != 16 {
            out.push_str(&format!("html{{font-size:{size}px}}"));
        }
        out
    }
}

/// Zwischengespeicherter Stand (wird bei jedem Seitenaufruf gebraucht).
#[derive(Clone, Default)]
pub struct Cached {
    pub settings: Settings,
    pub assets: BTreeMap<String, DateTime<Utc>>,
}

pub async fn load(s: &AppState) -> anyhow::Result<Cached> {
    let row: Option<(Value,)> = sqlx::query_as("SELECT settings FROM branding WHERE tenant_id = $1").bind(s.tenant_id).fetch_optional(&s.db).await?;
    let settings = row.and_then(|(v,)| serde_json::from_value::<Settings>(v).ok()).unwrap_or_default().upgrade_default();
    let assets: Vec<(String, DateTime<Utc>)> = sqlx::query_as("SELECT kind, updated_at FROM branding_assets WHERE tenant_id = $1").bind(s.tenant_id).fetch_all(&s.db).await?;
    Ok(Cached { settings, assets: assets.into_iter().collect() })
}

async fn reload(s: &AppState) -> ApiResult<()> {
    let fresh = load(s).await?;
    *s.branding.write().unwrap() = fresh;
    Ok(())
}

fn whitelabel_allowed(_s: &AppState) -> bool {
    true
}

/// Öffentliche Sicht (auch für die Login-Seite).
fn public_json(s: &AppState) -> Value {
    let b = s.branding.read().unwrap().clone();
    let whitelabel = whitelabel_allowed(s);
    let asset = |k: &str| b.assets.get(k).map(|t| format!("/api/branding/{k}?v={}", t.timestamp_millis()));
    // Die Startseite ist nur für angemeldete Benutzer (GET /api/home).
    let mut settings = serde_json::to_value(&b.settings).unwrap_or_default();
    if let Some(o) = settings.as_object_mut() {
        o.remove("home");
    }
    json!({
        "settings": settings,
        "logo_url": asset("logo"),
        "logo_light_url": asset("logo_light"),
        "icon_url": asset("icon"),
        "login_logo_url": asset("login_logo"),
        "welcome_url": asset("welcome"),
        "favicon_url": asset("favicon"),
        "background_url": asset("background"),
        "app_background_url": asset("app_background"),
        "powered_by": !(whitelabel && b.settings.hide_powered_by),
        "whitelabel_allowed": whitelabel,
    })
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/branding", get(get_public))
        .route("/api/branding/{kind}", get(get_asset))
        .route("/api/admin/branding", get(get_admin).put(save))
        .route("/api/admin/branding/themes", get(themes))
        .route("/api/home", get(home))
        .route("/api/admin/branding/reset", post(reset))
        .route("/api/admin/branding/{kind}", put(upload).delete(delete_asset))
}

async fn get_public(State(s): State<AppState>) -> Json<Value> {
    Json(public_json(&s))
}

fn valid_kind(kind: &str) -> ApiResult<()> {
    if matches!(kind, "logo" | "logo_light" | "icon" | "login_logo" | "welcome" | "favicon" | "background" | "app_background") { Ok(()) } else { Err(ApiError::NotFound) }
}

async fn get_asset(State(s): State<AppState>, Path(kind): Path<String>) -> ApiResult<Response> {
    valid_kind(&kind)?;
    let row: Option<(String, Vec<u8>)> = sqlx::query_as("SELECT content_type, data FROM branding_assets WHERE tenant_id = $1 AND kind = $2")
        .bind(s.tenant_id)
        .bind(&kind)
        .fetch_optional(&s.db)
        .await?;
    let (ct, data) = row.ok_or(ApiError::NotFound)?;
    let mut resp = data.into_response();
    let h = resp.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_str(&ct).map_err(anyhow::Error::from)?);
    // URL enthält die Version (?v=…), daher lange cachebar.
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("public, max-age=31536000, immutable"));
    // SVGs dürfen beim direkten Aufruf keine Skripte ausführen.
    h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("default-src 'none'; style-src 'unsafe-inline'; sandbox"));
    Ok(resp)
}

/// Wie `/api/branding`, aber mit der Startseite (für die Design-Seite).
async fn get_admin(AdminUser(_): AdminUser, State(s): State<AppState>) -> Json<Value> {
    let mut v = public_json(&s);
    v["settings"]["home"] = serde_json::to_value(&s.branding.read().unwrap().settings.home).unwrap_or_default();
    Json(v)
}

/// Startseite für angemeldete Benutzer (Videos mit Anbieter/ID wie bei den Seiten).
async fn home(_user: crate::auth::CurrentUser, State(s): State<AppState>) -> Json<Value> {
    let h = s.branding.read().unwrap().settings.home.clone();
    let render = |b: &[crate::routes::cms::Block]| crate::routes::cms::render(&serde_json::to_value(b).unwrap_or_default());
    Json(json!({
        "blocks_top": render(&h.blocks_top),
        "blocks_bottom": render(&h.blocks_bottom),
        "server_list": h.server_list,
        "server_view": h.server_view,
        "title": h.title,
    }))
}

mod embedded_themes {
    include!(concat!(env!("OUT_DIR"), "/themes.rs"));
}

/// Fertige Designs aus dem Ordner `themes/` (beim Bauen eingebettet).
async fn themes(AdminUser(_): AdminUser) -> Json<Value> {
    let list: Vec<Value> = embedded_themes::THEMES
        .iter()
        .filter_map(|(id, text)| {
            let mut v: Value = serde_json::from_str(text).ok()?;
            v["id"] = json!(id);
            Some(v)
        })
        .collect();
    Json(json!(list))
}

async fn save(AdminUser(admin): AdminUser, State(s): State<AppState>, Json(input): Json<Settings>) -> ApiResult<Json<Value>> {
    let assets: Vec<(uuid::Uuid,)> = sqlx::query_as("SELECT id FROM cms_assets WHERE tenant_id = $1").bind(s.tenant_id).fetch_all(&s.db).await?;
    let assets: Vec<uuid::Uuid> = assets.into_iter().map(|(id,)| id).collect();
    let settings = input.validate()?.validate_home(&assets)?;
    sqlx::query(
        "INSERT INTO branding (tenant_id, settings, updated_at) VALUES ($1, $2, now())
         ON CONFLICT (tenant_id) DO UPDATE SET settings = EXCLUDED.settings, updated_at = now()",
    )
    .bind(s.tenant_id)
    .bind(serde_json::to_value(&settings).map_err(anyhow::Error::from)?)
    .execute(&s.db)
    .await?;
    reload(&s).await?;
    s.audit(Some(admin.id), None, "branding.update", json!({})).await;
    Ok(Json(public_json(&s)))
}

async fn reset(AdminUser(admin): AdminUser, State(s): State<AppState>) -> ApiResult<Json<Value>> {
    sqlx::query("DELETE FROM branding WHERE tenant_id = $1").bind(s.tenant_id).execute(&s.db).await?;
    sqlx::query("DELETE FROM branding_assets WHERE tenant_id = $1").bind(s.tenant_id).execute(&s.db).await?;
    reload(&s).await?;
    s.audit(Some(admin.id), None, "branding.reset", json!({})).await;
    Ok(Json(public_json(&s)))
}

/// Erkennt das Bildformat am Inhalt (nicht an der Dateiendung).
pub(crate) fn sniff_image(data: &[u8]) -> Option<&'static str> {
    if data.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        return Some("image/png");
    }
    if data.starts_with(&[0xff, 0xd8, 0xff]) {
        return Some("image/jpeg");
    }
    if data.len() > 12 && &data[0..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    if data.starts_with(&[0, 0, 1, 0]) {
        return Some("image/x-icon");
    }
    let head = String::from_utf8_lossy(&data[..data.len().min(512)]).trim_start_matches('\u{feff}').trim_start().to_lowercase();
    if head.starts_with("<svg") || (head.starts_with("<?xml") && head.contains("<svg")) {
        return Some("image/svg+xml");
    }
    None
}

async fn upload(AdminUser(admin): AdminUser, State(s): State<AppState>, Path(kind): Path<String>, body: Bytes) -> ApiResult<Json<Value>> {
    valid_kind(&kind)?;
    let max = match kind.as_str() {
        "favicon" | "icon" => 256 * 1024,
        "logo" | "logo_light" | "login_logo" => 1024 * 1024,
        _ => 4 * 1024 * 1024, // Hintergründe, Startseitenbild
    };
    if body.is_empty() || body.len() > max {
        return Err(bad(format!("Datei zu groß (max. {} KB)", max / 1024)));
    }
    let ct = sniff_image(&body).ok_or_else(|| bad("Nur PNG, JPEG, WebP, SVG oder ICO erlaubt"))?;
    sqlx::query(
        "INSERT INTO branding_assets (tenant_id, kind, content_type, data, updated_at) VALUES ($1, $2, $3, $4, now())
         ON CONFLICT (tenant_id, kind) DO UPDATE SET content_type = EXCLUDED.content_type, data = EXCLUDED.data, updated_at = now()",
    )
    .bind(s.tenant_id)
    .bind(&kind)
    .bind(ct)
    .bind(body.to_vec())
    .execute(&s.db)
    .await?;
    reload(&s).await?;
    s.audit(Some(admin.id), None, "branding.upload", json!({ "kind": kind })).await;
    Ok(Json(public_json(&s)))
}

async fn delete_asset(AdminUser(_): AdminUser, State(s): State<AppState>, Path(kind): Path<String>) -> ApiResult<Json<Value>> {
    valid_kind(&kind)?;
    sqlx::query("DELETE FROM branding_assets WHERE tenant_id = $1 AND kind = $2").bind(s.tenant_id).bind(&kind).execute(&s.db).await?;
    reload(&s).await?;
    Ok(Json(public_json(&s)))
}

// ---------------- Einsetzen in index.html ----------------

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Liefert die SPA-Startseite mit eingesetztem Design (Titel, Favicon, Farben, eigenes CSS).
pub async fn index(State(s): State<AppState>) -> Response {
    let Some(template) = s.index_html.as_ref() else {
        return (StatusCode::NOT_FOUND, "Weboberfläche nicht gefunden").into_response();
    };
    let public = public_json(&s);
    let b = s.branding.read().unwrap().clone();
    let boot = serde_json::to_string(&public).unwrap_or_default().replace('<', "\\u003c");
    let favicon = public["favicon_url"].as_str().map(|u| format!(r#"<link rel="icon" href="{}">"#, escape_html(u))).unwrap_or_default();
    // Gewählte Variante (hell/dunkel) vor dem ersten Zeichnen setzen – kein Aufblitzen.
    // Nonce pro Aufruf: nur diese beiden eingebetteten Skripte dürfen laufen (Content-Security-Policy).
    let nonce = crate::crypto::random_token(18);
    let theme = if b.settings.theme_switch {
        format!(r#"<script nonce="{nonce}">try{{var t=localStorage.getItem("nexo:theme");if(t==="light"||t==="dark")document.documentElement.dataset.theme=t}}catch(e){{}}</script>"#)
    } else {
        String::new()
    };
    // Hintergrundbild des Panels als CSS-Variable (URL stammt vom Panel selbst, nur Ziffern im Zeitstempel).
    let app_bg = public["app_background_url"].as_str().map(|u| format!(r#":root{{--app-bg-image:url("{}")}}"#, u.replace(['"', '\\', '<'], ""))).unwrap_or_default();
    let inject = format!(
        r#"{favicon}<style id="brand-vars">{}{app_bg}</style><style id="brand-css">{}</style>{theme}<script nonce="{nonce}">window.__BRANDING__={boot}</script>"#,
        b.settings.css_vars(),
        b.settings.custom_css
    );
    let html = template
        .replacen("<html lang=\"de\">", &format!("<html lang=\"de\"{}>", b.settings.html_attrs()), 1)
        .replace("<title>NexoraGamePanel</title>", &format!("<title>{}</title>", escape_html(&b.settings.name)))
        .replace("</head>", &format!("{inject}</head>"));
    // Keine fremden Skripte, Bilder, Schriften oder Verbindungen: schützt vor eingeschleustem Code und
    // verhindert, dass Besucher-IPs an Dritte gehen (auch nicht über eigenes CSS des Hosters).
    // Die eigene Domain zusätzlich erlauben: Der Einrichtungsassistent läuft noch über
    // http://<IP> und muss am Ende prüfen, ob https://<domain> schon antwortet – sonst blockiert
    // der Browser diese Prüfung und der Assistent wartet ewig. Steht die Domain beim Laden der
    // Seite noch nicht fest (Einrichtung läuft, Domain wird erst im Assistenten gewählt), ist
    // jede HTTPS-Adresse erlaubt; danach nur noch die eigene. Die Domain ist bei der Einrichtung
    // streng geprüft (nur Buchstaben, Ziffern, Punkt, Bindestrich).
    let domain = s.site.domain();
    let own = if domain.is_empty() {
        " https:".to_string()
    } else if domain.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') {
        format!(" https://{domain}")
    } else {
        String::new()
    };
    let csp = format!(
        "default-src 'self'; script-src 'self' 'nonce-{nonce}'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; \
         connect-src 'self'{own}; worker-src 'self' blob:; frame-src 'self' https://www.youtube-nocookie.com https://player.vimeo.com; frame-ancestors 'self'; object-src 'none'; base-uri 'none'; form-action 'self'"
    );
    ([(header::CACHE_CONTROL, "no-cache".to_string()), (header::CONTENT_SECURITY_POLICY, csp)], Html(html)).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_and_normalizes() {
        let mut s = Settings::default();
        s.colors.insert("accent".into(), "#FF0000".into());
        let v = s.clone().validate().unwrap();
        assert_eq!(v.colors["accent"], "#ff0000");
        assert_eq!(v.colors["bg"], "#0c0d10"); // fehlende Farben werden ergänzt

        let mut bad_color = Settings::default();
        bad_color.colors.insert("accent".into(), "red".into());
        assert!(bad_color.validate().is_err());

        let css = Settings { custom_css: "body{} </style><script>alert(1)</script>".into(), ..Default::default() };
        assert!(css.validate().is_err());

        let mut link = Settings::default();
        link.links.push(Link { label: "x".into(), url: "javascript:alert(1)".into() });
        assert!(link.validate().is_err());
    }

    #[test]
    fn layout_options_and_theme_switch() {
        let mut s = Settings { theme_switch: true, density: "compact".into(), ..Default::default() };
        let css = s.clone().validate().unwrap().css_vars();
        assert!(css.contains(r#":root[data-theme="light"]{--color-bg:#f6f7fb;"#) && css.contains("html{font-size:14px}"), "{css}");
        s.nav_links.push(NavLink { label: "Discord".into(), url: "javascript:alert(1)".into(), icon: "link".into() });
        assert!(s.clone().validate().is_err());
        s.nav_links[0].url = "https://discord.gg/x".into();
        s.nav_links[0].icon = "<script>".into();
        assert_eq!(s.clone().validate().unwrap().nav_links[0].icon, "link", "unbekanntes Symbol → Standard");
        assert!(Settings { layout: "floating".into(), ..Default::default() }.validate().is_err());
        assert!(Settings { logo_height: 200, ..Default::default() }.validate().is_err());
        // Alte gespeicherte Einstellungen ohne die neuen Felder lassen sich weiter laden.
        let old: Settings = serde_json::from_value(serde_json::json!({ "name": "Alt", "theme": "dark" })).unwrap();
        assert_eq!((old.layout.as_str(), old.logo_height), ("sidebar", 32));
    }

    #[test]
    fn old_default_design_is_upgraded() {
        let old: Settings = serde_json::from_value(serde_json::json!({ "preset": "nexo", "colors": old_default_colors(), "radius": "medium" })).unwrap();
        let up = old.upgrade_default();
        assert_eq!((up.preset.as_str(), up.radius.as_str()), ("graphit", "medium"));
        assert_eq!(up.colors, default_colors());
        // Eigene Farben bleiben unangetastet.
        let mut own = old_default_colors();
        own.insert("accent".into(), "#22c55e".into());
        let custom: Settings = serde_json::from_value(serde_json::json!({ "preset": "nexo", "colors": own.clone() })).unwrap();
        assert_eq!(custom.upgrade_default().colors, own);
        let forge: Settings = serde_json::from_value(serde_json::json!({ "preset": "forge", "colors": forge_colors(), "radius": "small" })).unwrap();
        assert_eq!(forge.upgrade_default().colors, default_colors());
        // Unverändertes „Nexora“ (bis 0.2.2) wird zu „Graphit“, mit Inter statt Systemschrift.
        let nx: Settings = serde_json::from_value(serde_json::json!({ "preset": "nexora", "colors": nexora_colors(), "radius": "small", "font": "system" })).unwrap();
        let nx = nx.upgrade_default();
        assert_eq!((nx.preset.as_str(), nx.font.as_str()), ("graphit", "inter"));
        let named: Settings = serde_json::from_value(serde_json::json!({ "name": "NexoForge" })).unwrap();
        assert_eq!(named.upgrade_default().name, "NexoraGamePanel");
        let mine: Settings = serde_json::from_value(serde_json::json!({ "name": "MeinHost Panel" })).unwrap();
        assert_eq!(mine.upgrade_default().name, "MeinHost Panel");
    }

    #[test]
    fn bundled_themes_are_valid() {
        assert!(!embedded_themes::THEMES.is_empty());
        for (id, text) in embedded_themes::THEMES {
            let v: Value = serde_json::from_str(text).unwrap_or_else(|e| panic!("themes/{id}.json: {e}"));
            assert!(v["name"].as_str().is_some_and(|n| !n.is_empty()), "{id}: name fehlt");
            let mut base = serde_json::to_value(Settings::default()).unwrap();
            for (k, val) in v["style"].as_object().unwrap_or_else(|| panic!("{id}: style fehlt")) {
                assert!(base.get(k).is_some(), "{id}: unbekanntes Feld {k}");
                base[k] = val.clone();
            }
            let s: Settings = serde_json::from_value(base).unwrap();
            s.validate().unwrap_or_else(|e| panic!("{id}: {e:?}"));
        }
    }

    #[test]
    fn style_options() {
        let s = Settings { card_style: "glass".into(), font_size: "large".into(), density: "compact".into(), heading_font: "serif".into(), ..Default::default() }.validate().unwrap();
        let css = s.css_vars();
        assert!(css.contains("html{font-size:15px}") && css.contains("--font-heading:ui-serif"), "{css}");
        assert!(s.html_attrs().contains(r#"data-card="glass""#));
        assert!(Settings { card_style: "x\"><script>".into(), ..Default::default() }.validate().is_err());
        assert!(Settings { accent2: "red".into(), ..Default::default() }.validate().is_err());
        assert_eq!(shifted_color("#ff0000"), "#ffaa00");
    }

    #[test]
    fn readable_text_on_accent() {
        assert_eq!(on_color("#ffd60a"), "#0b0d12"); // Gelb → dunkle Schrift
        assert_eq!(on_color("#1d4ed8"), "#ffffff"); // Dunkelblau → weiße Schrift
        assert!(Settings::default().css_vars().contains("--color-on-accent:#ffffff"));
    }

    #[test]
    fn sniffs_images() {
        assert_eq!(sniff_image(b"\x89PNG\r\n\x1a\n...."), Some("image/png"));
        assert_eq!(sniff_image(b"  <svg xmlns='http://www.w3.org/2000/svg'></svg>"), Some("image/svg+xml"));
        assert_eq!(sniff_image(b"<html><script>"), None);
    }
}
