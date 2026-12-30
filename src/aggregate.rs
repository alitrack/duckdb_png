use super::*;
use std::collections::BTreeMap;
// Store sparse pixels until finalize to avoid a full canvas per thread and group.
#[derive(Default)]
struct Pixels {
    dims: Option<(u32, u32)>,
    map: BTreeMap<usize, [u8; 3]>,
}
impl Pixels {
    fn set(&mut self, d: (u32, u32)) -> Res<Config> {
        if self.dims.is_some_and(|x| x != d) {
            return Err("inconsistent PNG dimensions");
        };
        self.dims = Some(d);
        let cfg = Config {
            w: d.0,
            h: d.1,
            channels: 3,
            ..Config::default()
        };
        cfg.size()?;
        Ok(cfg)
    }
    fn insert(&mut self, k: usize, rgb: [u8; 3]) -> Res<()> {
        if self.map.insert(k, rgb).is_some() {
            return Err("png_agg requires distinct coordinates");
        }
        Ok(())
    }
    fn update(&mut self, r: &[i64]) -> Res<()> {
        let dim = |n| u32::try_from(n).map_err(|_| "invalid dimension");
        let cfg = self.set((dim(r[5])?, dim(r[6])?))?;
        let byte = |n| u8::try_from(n).map_err(|_| "invalid channel");
        self.insert(
            cfg.index(r[0], r[1])?,
            [byte(r[2])?, byte(r[3])?, byte(r[4])?],
        )
    }
    fn merge(&mut self, src: &Self) -> Res<()> {
        if let Some(d) = src.dims {
            self.set(d)?;
            for (&k, &rgb) in &src.map {
                self.insert(k, rgb)?
            }
        }
        Ok(())
    }
    fn encode(&self) -> Res<Vec<u8>> {
        let (w, h) = self.dims.ok_or("empty group")?;
        let cfg = Config {
            w,
            h,
            channels: 3,
            ..Config::default()
        };
        let mut buf = vec![0; cfg.size()?];
        for (&k, v) in &self.map {
            buf[k..k + 3].copy_from_slice(v)
        }
        let mut out = Vec::new();
        let mut enc = cfg.encoder(&mut out)?;
        enc.write_image_data(&buf)
            .map_err(|_| "PNG encoding failed")?;
        enc.finish().map_err(|_| "PNG finish failed")?;
        Ok(out)
    }
}
type States = *mut duckdb_aggregate_state;
unsafe extern "C" fn size(_: duckdb_function_info) -> u64 {
    std::mem::size_of::<Pixels>() as u64
}
unsafe extern "C" fn start(_: duckdb_function_info, s: duckdb_aggregate_state) {
    s.cast::<Pixels>().write(Pixels::default())
}
unsafe fn at(s: States, k: usize) -> *mut Pixels {
    (*s.add(k)).cast()
}
unsafe extern "C" fn destroy(s: States, n: u64) {
    for k in 0..n as usize {
        at(s, k).drop_in_place()
    }
}
unsafe extern "C" fn update(i: duckdb_function_info, c: duckdb_data_chunk, s: States) {
    check!(
        rows(c, |k, r| (*at(s, k)).update(r)),
        duckdb_aggregate_function_set_error,
        i
    )
}
unsafe extern "C" fn combine(i: duckdb_function_info, a: States, b: States, n: u64) {
    for k in 0..n as usize {
        check!(
            (*at(b, k)).merge(&*at(a, k)),
            duckdb_aggregate_function_set_error,
            i
        )
    }
}
unsafe extern "C" fn finalize(
    i: duckdb_function_info,
    s: States,
    v: duckdb_vector,
    n: u64,
    offset: u64,
) {
    for k in 0..n {
        let p = &*at(s, k as usize);
        if p.dims.is_none() {
            duckdb_vector_ensure_validity_writable(v);
            duckdb_validity_set_row_invalid(duckdb_vector_get_validity(v), offset + k);
            continue;
        }
        check!(
            p.encode().map(|b| duckdb_vector_assign_string_element_len(
                v,
                offset + k,
                b.as_ptr().cast(),
                b.len() as u64
            )),
            duckdb_aggregate_function_set_error,
            i
        )
    }
}
pub unsafe fn register(c: duckdb_connection) -> bool {
    let mut f = duckdb_create_aggregate_function();
    duckdb_aggregate_function_set_name(f, c"png_agg".as_ptr());
    let mut t = duckdb_create_logical_type(DUCKDB_TYPE_DUCKDB_TYPE_BIGINT);
    for _ in 0..7 {
        duckdb_aggregate_function_add_parameter(f, t)
    }
    duckdb_destroy_logical_type(&mut t);
    let mut t = duckdb_create_logical_type(DUCKDB_TYPE_DUCKDB_TYPE_BLOB);
    duckdb_aggregate_function_set_return_type(f, t);
    duckdb_destroy_logical_type(&mut t);
    duckdb_aggregate_function_set_special_handling(f);
    duckdb_aggregate_function_set_functions(
        f,
        Some(size),
        Some(start),
        Some(update),
        Some(combine),
        Some(finalize),
    );
    duckdb_aggregate_function_set_destructor(f, Some(destroy));
    let ok = duckdb_register_aggregate_function(c, f) == 0;
    duckdb_destroy_aggregate_function(&mut f);
    ok
}
