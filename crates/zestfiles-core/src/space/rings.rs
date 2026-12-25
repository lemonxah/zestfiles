use super::Scan;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum What {
    Folder(u32),
    File { folder: u32, at: u32 },
    Rest { folder: u32, items: u64 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slice {
    pub what: What,
    pub ring: usize,
    pub start: f32,
    pub sweep: f32,
    pub bytes: u64,
    pub branch: What,
}

impl Slice {
    pub fn holds(&self, turn: f32) -> bool {
        (self.start..self.start + self.sweep).contains(&turn)
    }
}

pub fn rings(scan: &Scan, shown: u32, least: &[f32]) -> Vec<Slice> {
    let mut slices = Vec::new();
    fill(scan, shown, (0, 0.0, 1.0, None), least, &mut slices);
    slices
}

fn fill(
    scan: &Scan,
    id: u32,
    (ring, start, sweep, branch): (usize, f32, f32, Option<What>),
    least: &[f32],
    slices: &mut Vec<Slice>,
) {
    let folder = scan.folder(id);
    let whole = folder.total.bytes;
    let Some(least_here) = least.get(ring).copied().filter(|_| whole > 0) else {
        return;
    };
    let share = |bytes: u64| (bytes as f64 / whole as f64) as f32 * sweep;
    let files = folder.files.iter().zip(0..).map(|(file, at)| {
        let what = What::File { folder: id, at };
        (file.bytes, what)
    });
    let inner = folder
        .inner
        .iter()
        .map(|inner| (scan.folder(*inner).total.bytes, What::Folder(*inner)));
    let (mut large, mut rest, mut items) = (Vec::new(), folder.small.bytes, 0);
    if rest > 0 {
        items = folder.small.files;
    }
    for (bytes, what) in inner.chain(files).filter(|(bytes, _)| *bytes > 0) {
        if share(bytes) >= least_here {
            large.push((bytes, what));
        } else {
            rest += bytes;
            items += 1;
        }
    }
    large.sort_by_key(|(bytes, _)| std::cmp::Reverse(*bytes));
    let last = (rest, What::Rest { folder: id, items });
    let mut before = 0;
    for (bytes, what) in large.into_iter().chain([last]) {
        let slice = Slice {
            what,
            ring,
            start: start + share(before),
            sweep: share(bytes),
            bytes,
            branch: branch.unwrap_or(what),
        };
        before += bytes;
        if slice.sweep < least_here {
            continue;
        }
        slices.push(slice);
        if let What::Folder(inner) = what {
            let place = (ring + 1, slice.start, slice.sweep, Some(slice.branch));
            fill(scan, inner, place, least, slices);
        }
    }
}
