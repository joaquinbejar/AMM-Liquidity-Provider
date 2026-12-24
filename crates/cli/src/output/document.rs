//! Shows a report as tables, or saves it to a file.

use anyhow::{Context, Result, bail};
use prettytable::{Cell, Row, Table};
use serde::Serialize;
use std::path::Path;

/// A table with a title. The first row is the header.
pub struct Section {
    /// Title of the table.
    pub title: String,
    /// Header and rows.
    pub rows: Vec<Vec<String>>,
}

impl Section {
    /// Creates a table of names and values.
    pub fn values<const N: usize>(title: &str, values: [(&str, String); N]) -> Self {
        let mut rows = vec![vec!["Metric".to_string(), "Value".to_string()]];
        rows.extend(values.map(|(name, value)| vec![name.to_string(), value]));
        Self {
            title: title.to_string(),
            rows,
        }
    }
}

/// Content of a report, without format.
pub struct Document {
    /// Main title.
    pub title: String,
    /// Tables.
    pub sections: Vec<Section>,
    /// Assumptions behind the numbers.
    pub notes: Vec<String>,
}

impl Document {
    /// Prints the document in the terminal.
    pub fn print(&self) {
        println!("\n📊 {}", self.title);
        for section in &self.sections {
            println!("\n{}", section.title);
            let mut table = Table::new();
            for row in &section.rows {
                table.add_row(Row::new(row.iter().map(|c| Cell::new(c)).collect()));
            }
            table.printstd();
        }
        println!("\nAssumptions");
        for note in &self.notes {
            println!("- {note}");
        }
        println!();
    }

    fn to_markdown(&self) -> String {
        let mut text = format!("# {}\n", self.title);
        for section in &self.sections {
            text += &format!("\n## {}\n\n", section.title);
            for (i, row) in section.rows.iter().enumerate() {
                let cells: Vec<_> = row.iter().map(|c| c.replace('|', "\\|")).collect();
                text += &format!("| {} |\n", cells.join(" | "));
                if i == 0 {
                    text += &format!("|{}\n", " --- |".repeat(row.len()));
                }
            }
        }
        text += "\n## Assumptions\n\n";
        for note in &self.notes {
            text += &format!("- {note}\n");
        }
        text
    }

    fn to_html(&self) -> String {
        let title = escape_html(&self.title);
        let mut body = format!("<h1>{title}</h1>\n");
        for section in &self.sections {
            body += &format!("<h2>{}</h2>\n<table>\n", escape_html(&section.title));
            for (i, row) in section.rows.iter().enumerate() {
                let tag = if i == 0 { "th" } else { "td" };
                let cells: String = row
                    .iter()
                    .map(|c| format!("<{tag}>{}</{tag}>", escape_html(c)))
                    .collect();
                body += &format!("<tr>{cells}</tr>\n");
            }
            body += "</table>\n";
        }
        body += "<h2>Assumptions</h2>\n<ul>\n";
        for note in &self.notes {
            body += &format!("<li>{}</li>\n", escape_html(note));
        }
        format!(
            "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
             <title>{title}</title>\n<style>\n\
             body {{ font-family: sans-serif; margin: 40px; }}\n\
             table {{ border-collapse: collapse; }}\n\
             th, td {{ border: 1px solid #ddd; padding: 8px; text-align: left; }}\n\
             </style>\n</head>\n<body>\n{body}</ul>\n</body>\n</html>\n"
        )
    }

    fn to_csv(&self) -> String {
        let mut text = String::new();
        for section in &self.sections {
            for row in &section.rows {
                let cells: Vec<_> = row.iter().map(|c| escape_csv(c)).collect();
                text += &format!("{}\n", cells.join(","));
            }
            text.push('\n');
        }
        text
    }
}

/// Prints a report and, if there is a path, saves it. The extension of the
/// file selects the format: json, csv, html or md.
pub fn write_report(
    report: &impl Serialize,
    document: &Document,
    path: Option<&Path>,
) -> Result<()> {
    document.print();
    let Some(path) = path else {
        return Ok(());
    };
    let content = match path.extension().and_then(|e| e.to_str()) {
        Some("json") => serde_json::to_string_pretty(report)?,
        Some("csv") => document.to_csv(),
        Some("html") => document.to_html(),
        Some("md") => document.to_markdown(),
        _ => bail!("The output file must end in .json, .csv, .html or .md"),
    };
    std::fs::write(path, content).with_context(|| format!("Cannot write {}", path.display()))?;
    println!("Saved to {}", path.display());
    Ok(())
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn escape_csv(text: &str) -> String {
    if text.contains([',', '"', '\n']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document() -> Document {
        Document {
            title: "A <b> & c".to_string(),
            sections: vec![Section::values("Results", [("PnL", "1,5".to_string())])],
            notes: vec!["None".to_string()],
        }
    }

    #[test]
    fn formats_escape_their_content() {
        let document = document();
        assert_eq!(document.to_csv(), "Metric,Value\nPnL,\"1,5\"\n\n");
        assert!(document.to_html().contains("<h1>A &lt;b&gt; &amp; c</h1>"));
        assert!(
            document
                .to_markdown()
                .contains("| Metric | Value |\n| --- | --- |\n| PnL | 1,5 |")
        );
    }

    #[test]
    fn the_extension_selects_the_format() {
        let dir = std::env::temp_dir();
        let path = dir.join(format!("clmm-lp-report-{}.md", std::process::id()));
        write_report(&"data", &document(), Some(&path)).unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(saved, document().to_markdown());

        assert!(write_report(&"data", &document(), Some(Path::new("report.pdf"))).is_err());
    }
}
