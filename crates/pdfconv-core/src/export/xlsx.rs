use std::path::Path;

use rust_xlsxwriter::{Format, Workbook, Worksheet};

use super::tables_of;
use crate::model::{Block, DocumentIr};
use crate::{Error, Result};

/// "1,234.5" 같은 숫자 표기를 수로 읽는다. 값이 달라질 수 있는 경우는 문자열로 둔다:
/// 앞자리 0이 있는 코드(00123), 세 자리 묶음이 아닌 쉼표("3,5"), 15자리를 넘는 수(계좌번호 등).
pub fn parse_number(s: &str) -> Option<f64> {
    let t = s.trim();
    let body = t.strip_prefix(['-', '+']).unwrap_or(t);
    let (int, frac) = match body.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (body, None),
    };
    if int.is_empty() || frac.is_some_and(|f| f.is_empty() || !f.chars().all(|c| c.is_ascii_digit())) {
        return None;
    }
    let groups: Vec<&str> = int.split(',').collect();
    let all_digits = |g: &&str| !g.is_empty() && g.chars().all(|c| c.is_ascii_digit());
    if !groups.iter().all(all_digits) {
        return None;
    }
    if groups.len() > 1 && (groups[0].len() > 3 || groups[1..].iter().any(|g| g.len() != 3)) {
        return None;
    }
    let int_digits: String = groups.concat();
    if int_digits.len() > 1 && int_digits.starts_with('0') {
        return None;
    }
    if int_digits.len() + frac.map_or(0, str::len) > 15 {
        return None;
    }
    let sign = if t.starts_with('-') { "-" } else { "" };
    format!("{sign}{int_digits}{}{}", if frac.is_some() { "." } else { "" }, frac.unwrap_or("")).parse().ok()
}

fn write_rows(ws: &mut Worksheet, rows: &[Vec<String>], wrap: &Format) -> Result<()> {
    for (r, row) in rows.iter().enumerate() {
        for (c, cell) in row.iter().enumerate() {
            let (r, c) = (r as u32, c as u16);
            if cell.is_empty() {
                continue;
            }
            match parse_number(cell) {
                Some(n) => ws.write_number(r, c, n).map_err(Error::zip)?,
                None if cell.contains('\n') => ws.write_string_with_format(r, c, cell, wrap).map_err(Error::zip)?,
                None => ws.write_string(r, c, cell).map_err(Error::zip)?,
            };
        }
    }
    ws.set_autofit_max_width(400);
    ws.autofit();
    Ok(())
}

pub fn write_xlsx(path: &Path, ir: &DocumentIr) -> Result<()> {
    let mut wb = Workbook::new();
    let wrap = Format::new().set_text_wrap();
    let tables = tables_of(ir);
    if tables.is_empty() {
        // 표가 없으면 문단을 한 줄씩 넣는다
        let ws = wb.add_worksheet();
        ws.set_name("텍스트").map_err(Error::zip)?;
        let mut rows = vec![vec!["페이지".to_string(), "내용".to_string()]];
        for page in &ir.pages {
            for b in &page.blocks {
                if let Block::Paragraph(p) = b {
                    rows.push(vec![(page.index + 1).to_string(), p.text()]);
                }
            }
        }
        write_rows(ws, &rows, &wrap)?;
    } else {
        for (page_no, table_no, table) in tables {
            let ws = wb.add_worksheet();
            ws.set_name(format!("p{page_no}_표{table_no}")).map_err(Error::zip)?;
            write_rows(ws, &table.rows, &wrap)?;
        }
    }
    wb.save(path).map_err(Error::zip)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::parse_number;

    #[test]
    fn numbers() {
        assert_eq!(parse_number("1,234.5"), Some(1234.5));
        assert_eq!(parse_number("-12"), Some(-12.0));
        assert_eq!(parse_number("0.5"), Some(0.5));
        assert_eq!(parse_number("00123"), None);
        assert_eq!(parse_number("12%"), None);
        assert_eq!(parse_number("2024-01-02"), None);
        assert_eq!(parse_number("."), None);
        assert_eq!(parse_number("3,5"), None);
        assert_eq!(parse_number("12,"), None);
        assert_eq!(parse_number("1,2345"), None);
        assert_eq!(parse_number("1234567890123456"), None);
        assert_eq!(parse_number("+1,000,000"), Some(1_000_000.0));
        assert_eq!(parse_number("12."), None);
    }
}
