/// Reduces a project's Markdown/HTML description to readable plain text.
pub fn plain_text(markdown: &str) -> String {
    let mut no_tags = String::new();
    let mut in_tag = false;
    let mut chars = markdown.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '<' if chars.peek().is_some_and(|n| n.is_ascii_alphabetic() || *n == '/' || *n == '!') => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => no_tags.push(c),
            _ => {}
        }
    }
    let mut out = String::new();
    let mut blank = true;
    for line in no_tags.lines() {
        let line = strip_links(line);
        let line = line.trim().trim_start_matches(['#', '>']).trim().replace("**", "").replace('`', "");
        let rule = !line.is_empty() && line.chars().all(|c| "-=*_| :".contains(c));
        if line.is_empty() || rule {
            if !blank {
                out.push('\n');
                blank = true;
            }
            continue;
        }
        out.push_str(&line);
        out.push('\n');
        blank = false;
    }
    out.trim().to_string()
}

/// Drops images and turns `[label](url)` into `label`.
pub(crate) fn strip_links(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(start) = rest.find('[') {
        let image = rest[..start].ends_with('!');
        let Some(mid) = rest[start..].find("](").map(|i| start + i) else { break };
        let Some(end) = rest[mid..].find(')').map(|i| mid + i) else { break };
        out.push_str(&rest[..start - usize::from(image)]);
        if !image {
            out.push_str(&rest[start + 1..mid]);
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}
