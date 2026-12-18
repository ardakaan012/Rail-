//! Scene loading from a plain-text grid map.
//!
//! ```text
//! @name Docks
//! @cell 2
//! ##########
//! #P..L...X#
//! ##########
//! ```
//! `@key value` lines are metadata; every other non-empty line is a row of
//! tiles. Rows are padded to the widest row with `pad`. The game decides
//! what each character means. Text in, plain data out: no file I/O here, so
//! it works with `include_str!`, Android assets or a file read alike.

#[derive(Clone, Debug)]
pub struct GridMap {
    pub name: String,
    pub cell: f32,
    pub width: usize,
    pub height: usize,
    pub tiles: Vec<u8>,
    meta: Vec<(String, String)>,
}

impl GridMap {
    /// Build from rows (e.g. the `rows` of a scene file's `GridMap(..)` data).
    pub fn from_rows(name: &str, cell: f32, rows: &[&str], pad: u8) -> Result<GridMap, String> {
        let mut src = format!("@name {name}\n@cell {cell}\n");
        for r in rows {
            if r.trim().is_empty() || r.starts_with('@') || r.starts_with("//") {
                return Err("grid rows must not be empty or start with @ or //".into());
            }
            src.push_str(r);
            src.push('\n');
        }
        Self::parse(&src, pad)
    }

    /// Read `GridMap(cell: 2, rows: [..])` scene data.
    pub fn from_value(name: &str, v: &rail_assets::Value, pad: u8) -> Result<GridMap, String> {
        let cell = v.get("cell").and_then(|c| c.as_f32()).unwrap_or(2.0);
        let rows: Vec<&str> = v.get("rows").ok_or("GridMap data needs rows: [..]")?.items().iter().map(|r| r.as_str().ok_or("rows must be strings")).collect::<Result<_, _>>()?;
        Self::from_rows(name, cell, &rows, pad)
    }

    /// The inverse of `from_value`.
    pub fn to_value(&self) -> rail_assets::Value {
        use rail_assets::Value;
        let rows = self.tiles.chunks(self.width).map(|r| Value::Str(String::from_utf8_lossy(r).into_owned())).collect();
        Value::st("GridMap", vec![("cell", Value::num(self.cell)), ("rows", Value::List(rows))])
    }

    pub fn parse(src: &str, pad: u8) -> Result<GridMap, String> {
        let mut meta = Vec::new();
        let mut rows: Vec<&[u8]> = Vec::new();
        for (ln, line) in src.lines().enumerate() {
            let line = line.trim_end();
            if line.is_empty() || line.starts_with("//") {
                continue;
            }
            if let Some(rest) = line.strip_prefix('@') {
                let (k, v) = rest.split_once(char::is_whitespace).ok_or(format!("line {}: bad metadata", ln + 1))?;
                meta.push((k.to_string(), v.trim().to_string()));
                continue;
            }
            if !line.is_ascii() {
                return Err(format!("line {}: non-ASCII tile", ln + 1));
            }
            rows.push(line.as_bytes());
        }
        if rows.is_empty() {
            return Err("map has no rows".into());
        }
        let width = rows.iter().map(|r| r.len()).max().unwrap_or(0);
        let height = rows.len();
        let mut tiles = vec![pad; width * height];
        for (y, r) in rows.iter().enumerate() {
            tiles[y * width..y * width + r.len()].copy_from_slice(r);
        }
        let get = |k: &str| meta.iter().find(|(mk, _)| mk == k).map(|(_, v)| v.clone());
        let cell = match get("cell") {
            Some(v) => v.parse().map_err(|_| format!("bad @cell '{v}'"))?,
            None => 2.0,
        };
        Ok(GridMap { name: get("name").unwrap_or_else(|| "unnamed".into()), cell, width, height, tiles, meta })
    }

    pub fn meta(&self, key: &str) -> Option<&str> {
        self.meta.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    #[inline]
    pub fn get(&self, x: i32, y: i32) -> u8 {
        if x < 0 || y < 0 || x as usize >= self.width || y as usize >= self.height {
            return b'#';
        }
        self.tiles[y as usize * self.width + x as usize]
    }

    /// World XZ centre of a cell. The map is centred on the origin; row 0 is north (-Z).
    pub fn cell_center(&self, x: usize, y: usize) -> (f32, f32) {
        let ox = -(self.width as f32) * self.cell * 0.5;
        let oz = -(self.height as f32) * self.cell * 0.5;
        (ox + (x as f32 + 0.5) * self.cell, oz + (y as f32 + 0.5) * self.cell)
    }

    /// Cell containing a world XZ point (may be out of range).
    pub fn world_to_cell(&self, wx: f32, wz: f32) -> (i32, i32) {
        let ox = -(self.width as f32) * self.cell * 0.5;
        let oz = -(self.height as f32) * self.cell * 0.5;
        (((wx - ox) / self.cell).floor() as i32, ((wz - oz) / self.cell).floor() as i32)
    }

    /// All cells holding `ch`.
    pub fn find(&self, ch: u8) -> impl Iterator<Item = (usize, usize)> + '_ {
        self.tiles.iter().enumerate().filter(move |(_, &t)| t == ch).map(move |(i, _)| (i % self.width, i / self.width))
    }

    /// Horizontal runs of `ch` per row as (x0, x1_inclusive, y): lets the
    /// game merge walls into few long boxes.
    pub fn runs(&self, ch: u8) -> Vec<(usize, usize, usize)> {
        let mut out = Vec::new();
        for y in 0..self.height {
            let mut x = 0;
            while x < self.width {
                if self.tiles[y * self.width + x] == ch {
                    let x0 = x;
                    while x + 1 < self.width && self.tiles[y * self.width + x + 1] == ch {
                        x += 1;
                    }
                    out.push((x0, x, y));
                }
                x += 1;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = "@name Test\n@cell 3\n// comment\n#####\n#P.L#\n#..\n#####\n";

    #[test]
    fn parse_pads_and_reads_meta() {
        let m = GridMap::parse(SRC, b'#').unwrap();
        assert_eq!((m.width, m.height), (5, 4));
        assert_eq!(m.cell, 3.0);
        assert_eq!(m.name, "Test");
        assert_eq!(m.get(4, 2), b'#', "padded");
        assert_eq!(m.find(b'P').next(), Some((1, 1)));
        assert_eq!(m.get(-1, 0), b'#', "outside is solid");
    }

    #[test]
    fn runs_merge_rows() {
        let m = GridMap::parse(SRC, b'#').unwrap();
        let r = m.runs(b'#');
        assert!(r.contains(&(0, 4, 0)));
        assert!(r.contains(&(0, 0, 1)) && r.contains(&(4, 4, 1)));
    }

    #[test]
    fn coordinates_roundtrip() {
        let m = GridMap::parse(SRC, b'#').unwrap();
        let (wx, wz) = m.cell_center(3, 2);
        assert_eq!(m.world_to_cell(wx, wz), (3, 2));
    }

    #[test]
    fn errors_are_reported() {
        assert!(GridMap::parse("", b'#').is_err());
        assert!(GridMap::parse("@cell x\n#", b'#').is_err());
    }
}
