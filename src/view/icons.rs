//! Small monochrome SVG icons used by the ribbon and chrome.

use rune::Icon;

pub static NOTES: Icon = Icon {
    name: "rn-notes",
    view: 16.0,
    body: r#"<path d="M4 2.5H9L12.5 6V13.5H4Z" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round" fill="none"/><path d="M8.5 2.5V6.5H12.5" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round" fill="none"/>"#,
};
pub static PLUS: Icon = Icon {
    name: "rn-plus",
    view: 16.0,
    body: r#"<path d="M8 3.5V12.5M3.5 8H12.5" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/>"#,
};
pub static SEARCH: Icon = Icon {
    name: "rn-search",
    view: 16.0,
    body: r#"<circle cx="7" cy="7" r="3.75" stroke="currentColor" stroke-width="1.2" fill="none"/><path d="M10 10L12.75 12.75" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/>"#,
};
pub static CALENDAR: Icon = Icon {
    name: "rn-calendar",
    view: 16.0,
    body: r#"<rect x="2.5" y="3.5" width="11" height="10" rx="1.5" stroke="currentColor" stroke-width="1.2" fill="none"/><path d="M2.5 6.5H13.5M5.5 2V4.5M10.5 2V4.5" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/>"#,
};
pub static SLIDERS: Icon = Icon {
    name: "rn-sliders",
    view: 16.0,
    body: r#"<path d="M3 5H13M3 11H13" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/><circle cx="6" cy="5" r="1.6" fill="currentColor"/><circle cx="10.5" cy="11" r="1.6" fill="currentColor"/>"#,
};
pub static MCP: Icon = Icon {
    name: "rn-mcp",
    view: 16.0,
    body: r#"<path d="M4 12V5.5A1.5 1.5 0 0 1 5.5 4H10A2 2 0 0 1 12 6V10A2 2 0 0 1 10 12H6" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" fill="none"/><circle cx="6" cy="12" r="1.2" fill="currentColor"/>"#,
};
pub static SKILL: Icon = Icon {
    name: "rn-skill",
    view: 16.0,
    body: r#"<path d="M8 2L9.8 6.2L14 8L9.8 9.8L8 14L6.2 9.8L2 8L6.2 6.2Z" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round" fill="none"/>"#,
};
pub static CLOUD: Icon = Icon {
    name: "rn-cloud",
    view: 16.0,
    body: r#"<path d="M5 12.5H11.5A2.5 2.5 0 0 0 11.8 7.5A3.5 3.5 0 0 0 5.2 7.8A2.5 2.5 0 0 0 5 12.5Z" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round" fill="none"/>"#,
};
pub static GIT: Icon = Icon {
    name: "rn-git",
    view: 16.0,
    body: r#"<circle cx="5" cy="4" r="1.5" stroke="currentColor" stroke-width="1.2" fill="none"/><circle cx="5" cy="12" r="1.5" stroke="currentColor" stroke-width="1.2" fill="none"/><circle cx="11" cy="6" r="1.5" stroke="currentColor" stroke-width="1.2" fill="none"/><path d="M5 5.5V10.5M11 7.5C11 10 5 9 5 10.5" stroke="currentColor" stroke-width="1.2" fill="none"/>"#,
};
