//! Turns a [`Theme`] into **CSS loaded at runtime**, so a color palette can
//! be changed (or hand-edited on disk) without recompiling the app.
//!
//! Two outputs, because the app currently has two different text-widget
//! surfaces and they take color from two different mechanisms:
//!
//! 1. [`chrome_css`] — plain GTK4 CSS for the editor surface itself
//!    (background, text color, selection, caret) and for the parts of the
//!    chrome a hex value in the palette maps directly onto (the
//!    thematic-break `GtkSeparator`s use `horizontal_rule`). This is
//!    loaded into its own `GtkCssProvider` by `aletheia-ui/src/style.rs`
//!    (see `THEME_PROVIDER` there) **every time the theme changes**, which
//!    is the literal "CSS loaded at runtime" ask: no restart, no
//!    recompiling `style.css`.
//! 2. [`generate_scheme_xml`] — a GtkSourceView `<style-scheme>` XML
//!    document (GtkSourceView's equivalent of a VS Code / Zed color-theme
//!    file: per-token colors for `def:comment`, `def:string`,
//!    `markup:heading`, line numbers, current-line, bracket-match, ...).
//!    **Used by the `--text-editor` mode** (`aletheia-ui/src/texteditor`):
//!    its `sourceview5` views load this scheme to colour raw, unrendered text.
//!    The notes editor's source pane is still a plain `gtk::TextView`. This function exists so
//!    the *one* palette in `theme.rs` is already the single source of
//!    truth for both surfaces on the day that migration happens — the
//!    fenced-code-block token colors it describes (keyword/string/number/
//!    ...) are exactly `crate::syntax`'s [`crate::syntax::Category`]
//!    set, already in effect today via `GtkTextTag`s (see `tags.rs`). The
//!    XML is still generated and written to disk (not dead code) so it
//!    can be pointed at from a system GtkSourceView-aware tool, or
//!    hand-edited as a starting point, even before the migration lands.

use crate::theme::Theme;
use std::io;
use std::path::{Path, PathBuf};

/// Where generated scheme files live: `$XDG_CONFIG_HOME/aletheia/schemes/`
/// (falling back to `~/.config/aletheia/schemes/`), a sibling of
/// `aletheia-ui/src/config.rs`'s `user.css`. Kept here rather than in
/// `aletheia-ui::config` so this crate stays independent of the `-ui`
/// crate (see `ARCHITECTURE.md`'s dependency-direction rule).
pub fn schemes_dir() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| dirs_home().map(|h| h.join(".config")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("aletheia").join("schemes")
}

fn dirs_home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

/// Write `theme` as a GtkSourceView scheme XML file named `<id>.xml` under
/// [`schemes_dir`], creating the directory if needed. Returns the path
/// written to. Safe to call every time the theme changes — it's a few KB
/// of text, not a hot-path operation.
pub fn write_scheme_file(theme: &Theme, id: &str, display_name: &str) -> io::Result<PathBuf> {
    let dir = schemes_dir();
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{id}.xml"));
    std::fs::write(&path, generate_scheme_xml(theme, id, display_name))?;
    Ok(path)
}

/// Serialize `theme` into a GtkSourceView `<style-scheme>` document. Pure
/// string formatting — no GTK types touched, so it (like the rest of this
/// function's callers in tests) runs with no display server.
pub fn generate_scheme_xml(theme: &Theme, id: &str, display_name: &str) -> String {
    let e = &theme.editor;
    let s = &theme.syntax;
    let d = &theme.diagnostics;
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!-- Generated at runtime by aletheia-render-gtk::scheme from the Rust
     `Theme` in theme.rs — do not hand-edit if the app regenerates this on
     every launch; copy it to a new `<id>.xml` under the same directory
     first if you want a variant that survives a theme change. -->
<style-scheme id="{id}" _name="{display_name}" version="1.0">
  <author>Aletheia</author>
  <_description>{display_name} — generated color scheme</_description>

  <style name="text"                 foreground="{fg}" background="{bg}"/>
  <style name="selection"            foreground="{sel_fg}" background="{sel_bg}"/>
  <style name="cursor"               foreground="{cursor}"/>
  <style name="current-line"         background="{cur_line}"/>
  <style name="line-numbers"         foreground="{line_no}" background="{bg}"/>
  <style name="current-line-number"  foreground="{active_line_no}" bold="true"/>
  <style name="bracket-match"        background="{bracket}"/>
  <style name="bracket-mismatch"     background="{error}"/>
  <style name="search-match"         background="{search}"/>
  <style name="right-margin"         foreground="{indent}"/>
  <style name="draw-spaces"          foreground="{indent}"/>

  <style name="def:comment"          foreground="{comment}" italic="true"/>
  <style name="def:string"           foreground="{string}"/>
  <style name="def:number"           foreground="{number}"/>
  <style name="def:floating-point"   use-style="def:number"/>
  <style name="def:keyword"          foreground="{keyword}" bold="true"/>
  <style name="def:statement"        use-style="def:keyword"/>
  <style name="def:function"         foreground="{function}"/>
  <style name="def:type"             foreground="{type_}"/>
  <style name="def:identifier"       foreground="{variable}"/>
  <style name="def:constant"         foreground="{constant}"/>
  <style name="def:boolean"          foreground="{boolean}"/>
  <style name="def:builtin"          foreground="{builtin}"/>
  <style name="def:preprocessor"     foreground="{decorator}"/>
  <style name="def:special-char"     foreground="{escape_char}"/>
  <style name="def:operator"         foreground="{operator}"/>
  <style name="def:punctuation"      foreground="{punctuation}"/>
  <style name="def:net-address"      foreground="{link}" underline="single"/>
  <style name="def:error"            foreground="{error}" underline="error"/>
  <style name="def:warning"          foreground="{warning}" underline="error"/>
  <style name="def:note"             foreground="{info}" bold="true"/>

  <style name="markup:heading"       foreground="{heading1}" bold="true"/>
  <style name="markup:bold"          foreground="{bold_fg}" bold="true"/>
  <style name="markup:italic"        foreground="{italic_fg}" italic="true"/>
  <style name="markup:strikethrough" foreground="{strike_fg}" strikethrough="true"/>
  <style name="markup:link-text"     foreground="{link}" underline="single"/>
  <style name="markup:link-destination" foreground="{comment}" underline="single"/>
  <style name="markup:list-marker"   foreground="{list_marker}" bold="true"/>
  <style name="markup:raw-inline"    foreground="{inline_code_fg}" background="{inline_code_bg}"/>
  <style name="markup:raw-block"     foreground="{code_fg}" background="{code_bg}"/>

  <!-- The ids GtkSourceView's own language files (markdown, plain code, etc.)
       actually map to; this is what colours the unrendered text of the
       text editor. NOTE: never put two hyphens in a row inside an XML
       comment - that is a parser error and GtkSourceView then drops the
       whole scheme file. -->
  <style name="def:heading"          foreground="{heading1}" bold="true"/>
  <style name="def:emphasis"         foreground="{italic_fg}" italic="true"/>
  <style name="def:strong-emphasis"  foreground="{bold_fg}" bold="true"/>
  <style name="def:strikethrough"    foreground="{strike_fg}" strikethrough="true"/>
  <style name="def:inline-code"      foreground="{inline_code_fg}" background="{inline_code_bg}"/>
  <style name="def:preformatted-section" foreground="{code_fg}" background="{code_bg}"/>
  <style name="def:list-marker"      foreground="{list_marker}" bold="true"/>
  <style name="def:link-text"        foreground="{link}" underline="single"/>
  <style name="def:link-symbol"      foreground="{comment}"/>
  <style name="def:underlined"       foreground="{link}" underline="single"/>
  <style name="def:character"        use-style="def:string"/>
  <style name="def:special-constant" use-style="def:constant"/>
  <style name="def:shebang"          foreground="{comment}" bold="true"/>
  <style name="def:doc-comment-element" use-style="def:comment"/>
</style-scheme>
"#,
        fg = e.foreground,
        bg = e.background,
        sel_fg = e.selection_foreground,
        sel_bg = e.selection_background,
        cursor = e.cursor,
        cur_line = e.current_line_background,
        line_no = e.line_numbers,
        active_line_no = e.active_line_number,
        bracket = e.bracket_matching,
        search = e.search_highlight,
        indent = e.indent_guides,
        comment = s.comment,
        string = s.string,
        number = s.number,
        keyword = s.keyword,
        function = s.function,
        type_ = s.type_,
        variable = s.variable,
        constant = s.constant,
        boolean = s.boolean,
        builtin = s.builtin,
        decorator = s.decorator,
        escape_char = s.escape_character,
        operator = s.operator,
        punctuation = s.punctuation,
        link = theme.link,
        error = d.error,
        warning = d.warning,
        info = d.info,
        heading1 = theme.heading_colors[0],
        bold_fg = theme.bold_fg,
        italic_fg = theme.italic_fg,
        strike_fg = theme.strikethrough_fg,
        list_marker = theme.list_marker,
        inline_code_fg = theme.inline_code_fg,
        inline_code_bg = theme.inline_code_bg,
        code_fg = theme.code_fg,
        code_bg = theme.code_bg,
    )
}

/// Plain GTK4 CSS for the editor surface itself, scoped to
/// `.al-editor-textview` (both `source_view` and `preview_view` carry that
/// class — see `editor/mod.rs`) so it never bleeds into the sidebar, note
/// list or titlebar. Loaded by `aletheia-ui::style::apply_theme` into a
/// dedicated provider every time the theme changes.
///
/// `GtkTextView` has no native line-number gutter / current-line
/// highlight / bracket-match the way `GtkSourceView` does, so
/// `editor.line_numbers`, `.active_line_number`, `.current_line_background`
/// and `.bracket_matching` are intentionally **not** referenced here —
/// seeing them do nothing on a plain `TextView` would be more confusing
/// than leaving them unused until the `sourceview5` migration (see the
/// module doc above). `search_highlight` likewise isn't here: the find
/// bar already paints its own match tags (`source_search_tag` /
/// `preview_search_tag` in `editor/mod.rs`) directly from the same
/// `Theme` value, which is the equivalent mechanism for a `GtkTextTag`
/// surface.
pub fn chrome_css(theme: &Theme) -> String {
    let e = &theme.editor;
    format!(
        ".al-editor-textview {{ background-color: {bg}; color: {fg}; caret-color: {cursor}; }}\n\
         .al-editor-textview text {{ background-color: {bg}; color: {fg}; }}\n\
         .al-editor-textview text selection {{ background-color: {sel_bg}; color: {sel_fg}; }}\n\
         .al-hr {{ background-color: {hr}; min-height: 1px; }}\n",
        bg = e.background,
        fg = e.foreground,
        cursor = e.cursor,
        sel_bg = e.selection_background,
        sel_fg = e.selection_foreground,
        hr = theme.horizontal_rule,
    )
}

/// `true` if `path` looks like a scheme file this module would itself
/// generate (used by a "reset to generated" action in settings, so it
/// never deletes a scheme the user created by hand under a different
/// name).
pub fn is_generated_scheme_path(path: &Path) -> bool {
    path.starts_with(schemes_dir())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_is_well_formed_enough_to_find_every_tag() {
        let xml = generate_scheme_xml(&Theme::obsidian_warm(), "obsidian-warm", "Obsidian Warm");
        assert!(xml.starts_with("<?xml"));
        assert!(xml.contains(r#"id="obsidian-warm""#));
        assert!(xml.contains(r##"foreground="#C5A3C9""##)); // keyword
        assert!(xml.contains("</style-scheme>"));
        // Every `<style` tag is self-closed (`/>`) — a quick sanity check
        // against a format-string typo leaving one unclosed.
        for line in xml
            .lines()
            .filter(|l| l.trim_start().starts_with("<style "))
        {
            assert!(
                line.trim_end().ends_with("/>"),
                "unclosed style tag: {line:?}"
            );
        }
    }

    /// `--` inside an XML comment is a hard parser error ("Double hyphen
    /// within comment"); GtkSourceView then refuses the entire scheme.
    #[test]
    fn xml_comments_never_contain_double_hyphens() {
        for kind in [Theme::dark(), Theme::obsidian_warm()] {
            let xml = generate_scheme_xml(&kind, "t", "T");
            let mut rest = xml.as_str();
            while let Some(i) = rest.find("<!--") {
                let after = &rest[i + 4..];
                let j = after.find("-->").expect("unterminated comment");
                assert!(
                    !after[..j].contains("--"),
                    "double hyphen in comment: {}",
                    &after[..j]
                );
                rest = &after[j + 3..];
            }
        }
    }

    #[test]
    fn chrome_css_scopes_everything_to_the_editor_textview() {
        let css = chrome_css(&Theme::obsidian_warm());
        assert!(css.contains(".al-editor-textview"));
        assert!(!css.contains("window"));
    }
}
