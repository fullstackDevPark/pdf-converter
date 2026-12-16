use std::io::Write;
use std::path::Path;

use crate::model::Table;
use crate::{Error, Result};

pub fn write_csv(path: &Path, table: &Table) -> Result<()> {
    let mut file = std::io::BufWriter::new(std::fs::File::create(path)?);
    // Excel이 한글을 올바르게 읽도록 UTF-8 BOM을 붙인다
    file.write_all(b"\xEF\xBB\xBF")?;
    let mut w = ::csv::Writer::from_writer(file);
    for row in &table.rows {
        // 스프레드시트가 수식으로 실행하지 않도록, 수가 아닌데 =,@,+,- 로 시작하는 셀은 작은따옴표를 붙인다
        let safe = row.iter().map(|c| {
            let risky = c.starts_with(['=', '@']) || (c.starts_with(['+', '-']) && super::xlsx::parse_number(c).is_none() && c.len() > 1);
            if risky { format!("'{c}") } else { c.clone() }
        });
        w.write_record(safe).map_err(Error::zip)?;
    }
    w.flush()?;
    Ok(())
}
