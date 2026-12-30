//! 會寫出新檔案的工具。

use std::path::{Path, PathBuf};

use fm_core::tools::{Make, Skipped, ToolError};

use crate::util::{self, Meter, Output, Tick};

/// 做出了什麼。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Made {
    /// 新建的檔案（復原時丟回收筒）。
    pub created: Vec<PathBuf>,
    pub failed: Vec<Skipped>,
    /// 做成了、但使用者該知道的事。
    pub notes: Vec<String>,
}

/// 取消時回 `Err(Cancelled)`：分割、合併的半成品會清掉（清不掉的寫在 `made.notes`）；
/// 圖片留下已經做好的（在 `made` 裡）。
pub fn make(what: &Make, made: &mut Made, tick: &mut Tick) -> Result<(), ToolError> {
    let mut meter = Meter::new(tick);
    let parent = |p: &Path| p.parent().unwrap_or(p).to_path_buf();
    let write =
        |e: std::io::Error| ToolError::Failed(fm_core::t!(tools::cant_write(&util::why(&e))));
    match what {
        Make::Images { items, edit } => {
            meter.phase(fm_core::t!(tools::converting), items.len() as u64, 0)?;
            for item in items {
                meter.on(item)?;
                let result = Output::new(&parent(item))
                    .map_err(write)
                    .and_then(|mut out| {
                        let (name, note) = crate::image::convert(item, edit, &mut out)?;
                        Ok((out.keep(&name).map_err(write)?, note))
                    });
                match result {
                    Ok((path, note)) => {
                        made.created.push(path);
                        made.notes.extend(note);
                    }
                    Err(ToolError::Cancelled) => return Err(ToolError::Cancelled),
                    Err(ToolError::Failed(why)) => made.failed.push(Skipped {
                        path: item.clone(),
                        why,
                    }),
                }
                meter.progress.done += 1;
            }
            Ok(())
        }
        Make::Text {
            item,
            from,
            to,
            newline,
        } => {
            let size = util::metadata(item)
                .map_err(|e| util::failed(item, &e))?
                .len();
            meter.phase(fm_core::t!(tools::converting), 1, size)?;
            meter.on(item)?;
            let mut output = Output::new(&parent(item)).map_err(write)?;
            let (unreadable, unmappable) =
                crate::text::convert(item, *from, *to, *newline, &mut meter, &mut output)?;
            if unreadable > 0 {
                made.notes
                    .push(fm_core::t!(tools::unreadable_in_source(unreadable)));
            }
            if unmappable > 0 {
                made.notes
                    .push(fm_core::t!(tools::unmappable_replaced(unmappable)));
            }
            made.created
                .push(output.keep(&util::name_of(item)).map_err(write)?);
            Ok(())
        }
        Make::Split { item, part_size } => crate::split::split(item, *part_size, &mut meter, made),
        Make::Join { first } => crate::split::join(first, &mut meter, made),
    }
}
