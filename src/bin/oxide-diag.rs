//! Console diagnostics / headless export helper for Oxide Studio Publisher.
//!
//! This binary does not open a window. It exists so release/QA can:
//!  * collect printer/runtime diagnostics for the manual print matrix,
//!  * generate a known print-test PDF,
//!  * export a project headlessly (useful in CI and for driver tests), and
//!  * spellcheck free text, a UTF-8 text file, or a project with the Windows Spell Checking API.

use oxide_studio_publisher::spellcheck::{self, SpellIssue, SpellTarget};
use oxide_studio_publisher::*;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(run(&args));
}

fn print_help() {
    println!(
        "oxide-diag {}\n\
         Usage:\n\
           oxide-diag version\n\
           oxide-diag print-diagnostics [--out <file>]\n\
           oxide-diag print-sample --output <pdf> [--dpi 300] [--crop-marks] [--vector]\n\
           oxide-diag export-pdf --input <project.oxpub> --output <pdf> [--dpi N] [--pages 1-3,5] [--crop-marks] [--vector]\n\
           oxide-diag spellcheck [--ignored word,word] <text...>\n\
           oxide-diag spellcheck-file [--ignored word,word] <file>\n\
           oxide-diag spellcheck-project [--ignored word,word] <project.oxpub>\n\
         \n\
         export-pdf honours the project's saved Print Setup (including N-up and Booklet layouts).\n\
         spellcheck* uses the offline Windows Spell Checking API (English, en-US with en-GB fallback);\n\
         when the service is unavailable it reports that fact and exits successfully.",
        env!("CARGO_PKG_VERSION")
    );
}

fn run(args: &[String]) -> i32 {
    let Some(cmd) = args.first().map(String::as_str) else {
        print_help();
        return 0;
    };
    let rest = &args[1..];
    let result = match cmd {
        "help" | "--help" | "-h" => {
            print_help();
            Ok(())
        }
        "version" | "--version" => {
            println!("oxide-diag {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        "print-diagnostics" => cmd_print_diagnostics(rest),
        "print-sample" => cmd_print_sample(rest),
        "export-pdf" => cmd_export_pdf(rest),
        "spellcheck" => cmd_spellcheck(rest),
        "spellcheck-file" => cmd_spellcheck_file(rest),
        "spellcheck-project" => cmd_spellcheck_project(rest),
        other => Err(format!("unknown command '{other}' (try --help)")),
    };
    match result {
        Ok(()) => 0,
        Err(err) => {
            eprintln!("error: {err}");
            1
        }
    }
}

/// Split arguments into flags, options (`--name value` / `--name=value`) and positionals.
#[derive(Default)]
struct ParsedArgs {
    flags: Vec<String>,
    options: Vec<(String, String)>,
    positionals: Vec<String>,
}

fn parse_args(args: &[String], value_options: &[&str]) -> Result<ParsedArgs, String> {
    let mut out = ParsedArgs::default();
    let mut i = 0usize;
    while i < args.len() {
        let arg = &args[i];
        if let Some(eq) = arg.find('=') {
            let name = &arg[..eq];
            if name.starts_with("--") && value_options.contains(&name) {
                out.options
                    .push((name.to_string(), arg[eq + 1..].to_string()));
                i += 1;
                continue;
            }
        }
        if arg.starts_with("--") {
            if value_options.contains(&arg.as_str()) {
                let Some(value) = args.get(i + 1) else {
                    return Err(format!("option {arg} needs a value"));
                };
                out.options.push((arg.clone(), value.clone()));
                i += 2;
            } else {
                out.flags.push(arg.clone());
                i += 1;
            }
        } else {
            out.positionals.push(arg.clone());
            i += 1;
        }
    }
    Ok(out)
}

impl ParsedArgs {
    fn flag(&self, name: &str) -> bool {
        self.flags.iter().any(|f| f == name)
    }
    fn option(&self, name: &str) -> Option<&str> {
        self.options
            .iter()
            .rev()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if !parent.exists() {
        return Err(format!(
            "output directory does not exist: {}",
            parent.display()
        ));
    }
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "output path has no file name".to_string())?;
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp = parent.join(format!(".{name}.tmp-{}-{nonce}", std::process::id()));
    std::fs::write(&tmp, bytes).map_err(|e| format!("write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("finalize {}: {e}", path.display())
    })
}

fn cmd_print_diagnostics(args: &[String]) -> Result<(), String> {
    let parsed = parse_args(args, &["--out"])?;
    let report = collect_print_diagnostics();
    print!("{report}");
    if let Some(out) = parsed.option("--out") {
        let path = PathBuf::from(out);
        write_atomic(&path, report.as_bytes())?;
        println!("\nReport written to {}", path.display());
    }
    Ok(())
}

fn parse_ignored(parsed: &ParsedArgs) -> BTreeSet<String> {
    parsed
        .option("--ignored")
        .map(|raw| {
            raw.split(',')
                .map(|word| word.trim().to_string())
                .filter(|word| !word.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

fn print_spell_unavailable() {
    println!("Windows Spell Checking service: unavailable (no issues reported)");
    println!(
        "Install an English Windows language/spellchecking component to enable offline spellcheck."
    );
}

fn format_spell_suggestions(suggestions: &[String]) -> String {
    if suggestions.is_empty() {
        "(none)".to_string()
    } else {
        suggestions.join(", ")
    }
}

fn print_spell_issue(index: usize, issue: &SpellIssue, location: Option<&str>) {
    let where_prefix = location
        .map(|location| format!("{location} / "))
        .unwrap_or_default();
    println!(
        "{}. {where_prefix}bytes {}..{} \"{}\" - suggestions: {}",
        index + 1,
        issue.start,
        issue.end,
        issue.word,
        format_spell_suggestions(&issue.suggestions)
    );
    println!("   context: {}", issue.context);
}

fn document_issue_location(issue: &SpellIssue) -> String {
    let page = if issue.is_master {
        "Master".to_string()
    } else {
        format!("Page {}", issue.page_index + 1)
    };
    match &issue.target {
        SpellTarget::TextFrame => format!("{page} / element #{} / TextFrame", issue.element_id),
        SpellTarget::TableCell { row, col } => format!(
            "{page} / element #{} / Table r{} c{}",
            issue.element_id,
            row + 1,
            col + 1
        ),
    }
}

fn cmd_spellcheck(args: &[String]) -> Result<(), String> {
    let parsed = parse_args(args, &["--ignored"])?;
    let text = parsed.positionals.join(" ");
    if text.trim().is_empty() {
        return Err(
            "spellcheck requires non-empty <text> (use spellcheck-file for a file)".to_string(),
        );
    }
    if !spellcheck::available() {
        print_spell_unavailable();
        return Ok(());
    }
    let ignored = parse_ignored(&parsed);
    let issues = spellcheck::check_text(&text, &ignored);
    println!("Spellcheck service: available");
    println!("Text: {} byte(s), {} issue(s)", text.len(), issues.len());
    for (index, issue) in issues.iter().enumerate() {
        print_spell_issue(index, issue, None);
    }
    if issues.is_empty() {
        println!("No spelling issues found.");
    }
    Ok(())
}

fn cmd_spellcheck_file(args: &[String]) -> Result<(), String> {
    let parsed = parse_args(args, &["--ignored"])?;
    let Some(path) = parsed.positionals.first() else {
        return Err("spellcheck-file requires <file>".to_string());
    };
    if parsed.positionals.len() > 1 {
        return Err("spellcheck-file takes exactly one <file>".to_string());
    }
    let text = std::fs::read_to_string(path).map_err(|e| format!("read {path}: {e}"))?;
    // Treat a leading UTF-8 BOM (common from Windows editors/PowerShell) as encoding, not text.
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    if !spellcheck::available() {
        print_spell_unavailable();
        return Ok(());
    }
    let ignored = parse_ignored(&parsed);
    let issues = spellcheck::check_text(text, &ignored);
    println!("Spellcheck service: available");
    println!(
        "File: {path} ({} byte(s), {} issue(s))",
        text.len(),
        issues.len()
    );
    for (index, issue) in issues.iter().enumerate() {
        print_spell_issue(index, issue, None);
    }
    if issues.is_empty() {
        println!("No spelling issues found.");
    }
    Ok(())
}

fn cmd_spellcheck_project(args: &[String]) -> Result<(), String> {
    let parsed = parse_args(args, &["--ignored"])?;
    let Some(path) = parsed.positionals.first() else {
        return Err("spellcheck-project requires <project.oxpub>".to_string());
    };
    if parsed.positionals.len() > 1 {
        return Err("spellcheck-project takes exactly one <project.oxpub>".to_string());
    }
    if !spellcheck::available() {
        print_spell_unavailable();
        return Ok(());
    }
    let doc = load_project(Path::new(path))?;
    let ignored = parse_ignored(&parsed);
    let issues = spellcheck::check_document(&doc, &ignored);
    println!("Spellcheck service: available");
    println!(
        "Project: {path} ({} page(s), {} issue(s))",
        doc.pages.len(),
        issues.len()
    );
    for (index, issue) in issues.iter().enumerate() {
        let location = document_issue_location(issue);
        print_spell_issue(index, issue, Some(&location));
    }
    if issues.is_empty() {
        println!("No spelling issues found.");
    }
    Ok(())
}

fn progress_printer(current: usize, total: usize, stage: &str) {
    if total > 0 {
        eprintln!("  {stage}: {current}/{total}");
    } else {
        eprintln!("  {stage}");
    }
}

fn build_options(
    title: Option<&str>,
    author: Option<&str>,
    vector: bool,
    page_indices: Option<Vec<usize>>,
) -> PdfExportOptions {
    PdfExportOptions {
        jpeg_quality: None,
        vector,
        tagged: false,
        tagged_language: None,
        page_indices,
        metadata_title: title.map(str::to_string),
        metadata_author: author.map(str::to_string),
        metadata_creator: Some("Oxide Studio Publisher / oxide-diag".to_string()),
        grayscale: false,
        srgb_output_intent: false,
        custom_output_intent_icc: None,
        anchor_bookmarks: false,
    }
}

fn cmd_print_sample(args: &[String]) -> Result<(), String> {
    let parsed = parse_args(args, &["--output", "--dpi"])?;
    let output = parsed
        .option("--output")
        .ok_or_else(|| "print-sample requires --output <pdf>".to_string())?;
    let dpi = parsed
        .option("--dpi")
        .map(|s| s.parse::<f32>().map_err(|_| format!("invalid --dpi '{s}'")))
        .transpose()?
        .unwrap_or(300.0_f32);
    let doc = sample_print_test_document();
    let opts = build_options(
        Some(&doc.title),
        doc.author.as_deref(),
        parsed.flag("--vector"),
        None,
    );
    let cancel = AtomicBool::new(false);
    eprintln!("Rendering print test page at {dpi:.0} DPI...");
    let bytes = build_pdf_stream_with_options(
        &doc,
        parsed.flag("--crop-marks"),
        dpi,
        &opts,
        &cancel,
        &mut progress_printer,
    )?;
    let path = PathBuf::from(output);
    write_atomic(&path, &bytes)?;
    println!(
        "Wrote {} ({} bytes, {dpi:.0} DPI)",
        path.display(),
        bytes.len()
    );
    Ok(())
}

fn load_project(path: &Path) -> Result<PublisherDocument, String> {
    let content =
        std::fs::read_to_string(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let mut doc: PublisherDocument =
        serde_json::from_str(&content).map_err(|e| format!("parse {}: {e}", path.display()))?;
    doc.repair_loaded_document()
        .map_err(|e| format!("repair {}: {e}", path.display()))?;
    // Resolve relative image paths against the project folder, matching the GUI's open path.
    if let Some(base_dir) = path.parent() {
        let resolve = |elem: &mut LayoutElement| {
            if let ElementPayload::PictureFrame {
                image_path: Some(p),
                ..
            } = &mut elem.payload
            {
                let candidate = Path::new(p.as_str());
                if candidate.is_relative() {
                    let joined = base_dir.join(candidate);
                    if joined.exists() {
                        *p = joined.to_string_lossy().to_string();
                    }
                }
            }
        };
        for elem in doc.master_page.elements.values_mut() {
            resolve(elem);
        }
        for page in &mut doc.pages {
            for elem in page.elements.values_mut() {
                resolve(elem);
            }
        }
    }
    Ok(doc)
}

fn cmd_export_pdf(args: &[String]) -> Result<(), String> {
    let parsed = parse_args(args, &["--input", "--output", "--dpi", "--pages"])?;
    let input = parsed
        .option("--input")
        .ok_or_else(|| "export-pdf requires --input <project.oxpub>".to_string())?;
    let output = parsed
        .option("--output")
        .ok_or_else(|| "export-pdf requires --output <pdf>".to_string())?;
    let doc = load_project(Path::new(input))?;
    let mut settings = doc.print_setup.clone().unwrap_or_default();
    if let Some(dpi) = parsed.option("--dpi") {
        settings.print_dpi = dpi
            .parse::<f32>()
            .map_err(|_| format!("invalid --dpi '{dpi}'"))?;
    }
    if let Some(pages) = parsed.option("--pages") {
        settings.print_all_pages = false;
        settings.page_range_text = pages.to_string();
    }
    let vector = parsed.flag("--vector") || settings.pdf_vector;
    let include_marks = parsed.flag("--crop-marks") || settings.draw_crop_marks;

    if settings.layout_mode == PrintLayoutMode::OnePagePerSheet {
        let page_indices = if settings.print_all_pages && parsed.option("--pages").is_none() {
            None
        } else {
            let indices = settings
                .validate_page_range(doc.pages.len())
                .map_err(|e| format!("invalid page range: {e}"))?;
            if indices.is_empty() {
                return Err("no pages selected".to_string());
            }
            Some(indices)
        };
        let opts = build_options(
            Some(&doc.title),
            doc.author.as_deref(),
            vector,
            page_indices,
        );
        let cancel = AtomicBool::new(false);
        eprintln!(
            "Exporting {} page(s) at {:.0} DPI{}...",
            opts.page_indices.as_ref().map_or(doc.pages.len(), Vec::len),
            settings.print_dpi,
            if vector { " (vector)" } else { "" }
        );
        let bytes = build_pdf_stream_with_options(
            &doc,
            include_marks,
            settings.print_dpi,
            &opts,
            &cancel,
            &mut progress_printer,
        )?;
        let path = PathBuf::from(output);
        write_atomic(&path, &bytes)?;
        println!("Wrote {} ({} bytes)", path.display(), bytes.len());
        return Ok(());
    }

    // N-up / Booklet / step-and-repeat: the range is a sheet range.
    let grid = settings.calculate_grid(&doc);
    if parsed.option("--pages").is_some() || !settings.print_all_pages {
        let sheets = settings
            .validate_page_range(grid.total_sheets)
            .map_err(|e| format!("invalid sheet range: {e}"))?;
        if sheets.is_empty() {
            return Err("no sheets selected".to_string());
        }
    }
    let opts = build_options(Some(&doc.title), doc.author.as_deref(), vector, None);
    let cancel = AtomicBool::new(false);
    eprintln!(
        "Exporting N-up sheets ({} total, {} DPI){}...",
        grid.total_sheets,
        settings.print_dpi,
        if vector { " (vector)" } else { "" }
    );
    let bytes =
        build_nup_pdf_stream_with_options(&doc, &settings, &opts, &cancel, &mut progress_printer)?;
    let path = PathBuf::from(output);
    write_atomic(&path, &bytes)?;
    println!("Wrote {} ({} bytes)", path.display(), bytes.len());
    Ok(())
}
