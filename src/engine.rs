// Single self-contained module for the DuckDB PNG extension.
// Built as a cdylib (src/lib.rs) for native targets and as an
// `--example` staticlib (src/wasm_lib.rs) for the community-CI Wasm
// lane; both share this file and the `#[export_name = "png_init_c_api"]`
// entrypoint, so the two build targets are interchangeable at the C
// boundary.

pub type Res<T> = Result<T, &'static str>;
#[derive(Clone, Copy, Default)]
pub struct Config {
    pub w: u32,
    pub h: u32,
    pub frames: u32,
    pub ms: u32,
    pub plays: u32,
    pub channels: usize,
}
impl Config {
    pub fn size(self) -> Res<usize> {
        let n = u64::from(self.w) * u64::from(self.h);
        if n == 0 || n > 16_777_216 {
            return Err("PNG requires WIDTH and HEIGHT, maximum 16777216 pixels");
        }
        if !matches!(self.channels, 1 | 3 | 4) {
            return Err(
                "expected (x,y,gray), (x,y,r,g,b) or (x,y,r,g,b,a), prefixed by t for animation",
            );
        }
        if self.ms > 65535 || (self.frames > 0 && self.ms == 0) {
            return Err("FRAME_MS must be 1..65535");
        }
        Ok(n as usize * self.channels)
    }
    pub fn encoder<W: Write>(self, out: W) -> Res<png::Writer<W>> {
        self.size()?;
        let mut e = png::Encoder::new(out, self.w, self.h);
        e.set_color(match self.channels {
            1 => png::ColorType::Grayscale,
            3 if self.frames == 0 => png::ColorType::Rgb,
            _ => png::ColorType::Rgba,
        });
        e.set_compression(png::Compression::Fast);
        e.set_filter(png::Filter::NoFilter);
        if self.frames > 0 {
            e.set_animated(self.frames, self.plays)
                .map_err(|_| "invalid animation")?;
            e.set_frame_delay(self.ms as u16, 1000)
                .map_err(|_| "invalid delay")?;
        }
        e.write_header().map_err(|_| "PNG header failed")
    }
    pub fn index(self, x: i64, y: i64) -> Res<usize> {
        if x < 0 || y < 0 || x >= self.w as i64 || y >= self.h as i64 {
            return Err("pixel outside canvas");
        }
        Ok((y as usize * self.w as usize + x as usize) * self.channels)
    }
}
pub struct Frames<W: Write> {
    cfg: Config,
    buf: Vec<u8>,
    base: Vec<u8>,
    previous: Vec<u8>,
    t: i64,
    writer: png::Writer<W>,
}
impl<W: Write> Frames<W> {
    pub fn new(cfg: Config, w: W) -> Res<Self> {
        Ok(Self {
            cfg,
            buf: vec![0; cfg.size()?],
            base: Vec::new(),
            previous: Vec::new(),
            t: -1,
            writer: cfg.encoder(w)?,
        })
    }
    fn flush_frame(&mut self) -> Res<()> {
        // Opaque RGB permits lossless OVER deltas. RGBA needs SOURCE to clear alpha.
        let mut delta = Vec::new();
        let data = if self.cfg.frames != 0 && self.cfg.channels == 3 {
            delta.resize(self.buf.len() / 3 * 4, 0);
            if self.previous.is_empty() {
                self.previous.resize(self.buf.len(), 0)
            } else {
                self.writer
                    .set_blend_op(png::BlendOp::Over)
                    .map_err(|_| "blend failed")?;
            }
            for ((old, new), dst) in self
                .previous
                .as_chunks_mut::<3>()
                .0
                .iter_mut()
                .zip(self.buf.as_chunks::<3>().0)
                .zip(delta.as_chunks_mut::<4>().0)
            {
                if self.t == 0 || old != new {
                    dst[..3].copy_from_slice(new);
                    dst[3] = 255;
                    old.copy_from_slice(new)
                }
            }
            &delta
        } else {
            &self.buf
        };
        self.writer
            .write_image_data(data)
            .map_err(|_| "PNG frame write failed or compressed output exceeds 256 MiB")
    }
    pub fn put(&mut self, row: &[i64]) -> Res<()> {
        let c = self.cfg;
        let p = if c.frames > 0 {
            let t = row[0];
            if t < self.t || t > self.t + 1 || t >= c.frames as i64 {
                return Err(
                    "expected ordered consecutive t starting at zero, optional -1 background",
                );
            }
            if t != self.t {
                if self.t == -1 {
                    self.base = self.buf.clone()
                } else {
                    self.flush_frame()?;
                    self.buf.copy_from_slice(&self.base)
                }
                self.t = t;
            }
            &row[1..]
        } else {
            self.t = 0;
            row
        };
        let pos = c.index(p[0], p[1])?;
        for (i, v) in p[2..].iter().enumerate() {
            self.buf[pos + i] = u8::try_from(*v).map_err(|_| "channel outside 0..255")?
        }
        Ok(())
    }
    pub fn finish(mut self) -> Res<()> {
        if self.t + 1 != self.cfg.frames.max(1) as i64 {
            return Err("empty input or missing frames");
        };
        self.flush_frame()?;
        self.writer.finish().map_err(|_| "PNG finish failed")
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn limits() {
        let mut c = Config {
            w: 1,
            h: 1,
            channels: 1,
            ..Default::default()
        };
        assert_eq!(c.size(), Ok(1));
        assert!(c.index(-1, 0).is_err());
        c.h = u32::MAX;
        assert!(c.size().is_err());
    }
    #[test]
    fn frames() {
        let c = Config {
            w: 1,
            h: 1,
            frames: 2,
            channels: 1,
            ms: 80,
            plays: 0,
        };
        let mut f = Frames::new(c, Vec::new()).unwrap();
        assert!(f.put(&[1, 0, 0, 255]).is_err());
        f.put(&[0, 0, 0, 100]).unwrap();
        assert!(f.finish().is_err());
    }
}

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

use libduckdb_sys::*;
use std::{
    ffi::{c_void, CStr, CString},
    io::{self, Write},
    ptr::null_mut,
    sync::{Arc, Mutex},
};
macro_rules! check {
    ($expr:expr,$err:ident,$info:expr) => {
        if let Err(e) = $expr {
            $err(
                $info,
                CString::new(&*e.replace('\0', " ")).unwrap().as_ptr(),
            );
            return;
        }
    };
}
pub(crate) use check;
unsafe extern "C" fn free<T>(p: *mut c_void) {
    drop(Box::from_raw(p.cast::<T>()))
}
fn boxed<T>(v: T) -> *mut c_void {
    Box::into_raw(Box::new(v)).cast()
}
#[derive(Default, Clone)]
struct Output(Arc<Mutex<Vec<u8>>>);
impl Write for Output {
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        let mut v = self.0.lock().map_err(|_| io::ErrorKind::Other)?;
        if v.len() + b.len() > 256 << 20 {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        v.extend_from_slice(b);
        Ok(b.len())
    }
}
struct State {
    path: CString,
    out: Output,
    frames: Option<Frames<Output>>,
}
struct Value(duckdb_value);
impl Drop for Value {
    fn drop(&mut self) {
        unsafe { duckdb_destroy_value(&mut self.0) }
    }
}
unsafe fn string(p: *mut std::ffi::c_char) -> Res<String> {
    if p.is_null() {
        return Err("invalid PNG option");
    }
    let s = CStr::from_ptr(p).to_string_lossy().into_owned();
    duckdb_free(p.cast());
    Ok(s)
}
unsafe fn options(i: duckdb_copy_function_bind_info) -> Res<Config> {
    let mut c = Config {
        ms: 80,
        ..Default::default()
    };
    let opts = Value(duckdb_copy_function_bind_get_options(i));
    let ty = duckdb_get_value_type(opts.0);
    let mut timing = false;
    for j in 0..duckdb_struct_type_child_count(ty) {
        let name = string(duckdb_struct_type_child_name(ty, j))?;
        let v = Value(duckdb_get_struct_child(opts.0, j));
        let n = string(duckdb_get_varchar(v.0))?
            .parse::<u32>()
            .map_err(|_| "PNG options require unsigned integers")?;
        match name.as_str() {
            "WIDTH" => c.w = n,
            "HEIGHT" => c.h = n,
            "FRAME_MS" => {
                timing = true;
                c.ms = n
            }
            "LOOP" => {
                timing = true;
                c.plays = n
            }
            "FRAMES" if n > 0 => c.frames = n,
            _ => return Err("unknown PNG option or zero FRAMES"),
        }
    }
    if timing && c.frames == 0 {
        return Err("animation needs FRAMES");
    }
    let count = duckdb_copy_function_bind_get_column_count(i);
    c.channels = (count as usize).saturating_sub(2 + usize::from(c.frames > 0));
    c.size()?;
    for j in 0..count {
        let mut t = duckdb_copy_function_bind_get_column_type(i, j);
        let id = duckdb_get_type_id(t);
        duckdb_destroy_logical_type(&mut t);
        if !(2..=9).contains(&id) {
            return Err("PNG columns must be integers up to 64 bits");
        }
    }
    Ok(c)
}
unsafe extern "C" fn bind(i: duckdb_copy_function_bind_info) {
    check!(
        options(i).map(|c| duckdb_copy_function_bind_set_bind_data(
            i,
            boxed(c),
            Some(free::<Config>)
        )),
        duckdb_copy_function_bind_set_error,
        i
    )
}
unsafe extern "C" fn init(i: duckdb_copy_function_global_init_info) {
    let cfg = *duckdb_copy_function_global_init_get_bind_data(i).cast::<Config>();
    let path = CStr::from_ptr(duckdb_copy_function_global_init_get_file_path(i)).to_owned();
    let out = Output::default();
    check!(
        Frames::new(cfg, out.clone()).map(|f| duckdb_copy_function_global_init_set_global_state(
            i,
            boxed(Mutex::new(State {
                path,
                out,
                frames: Some(f)
            })),
            Some(free::<Mutex<State>>)
        )),
        duckdb_copy_function_global_init_set_error,
        i
    )
}
// DuckDB flattens COPY input before invoking the C sink. Chunk owns the buffers.
unsafe fn rows(
    chunk: duckdb_data_chunk,
    mut action: impl FnMut(usize, &[i64]) -> Res<()>,
) -> Res<()> {
    let mut cols = Vec::new();
    for j in 0..duckdb_data_chunk_get_column_count(chunk) {
        let v = duckdb_data_chunk_get_vector(chunk, j);
        let mut t = duckdb_vector_get_column_type(v);
        let id = duckdb_get_type_id(t);
        duckdb_destroy_logical_type(&mut t);
        cols.push((id, duckdb_vector_get_data(v), duckdb_vector_get_validity(v)))
    }
    let mut a = [0i64; 8];
    if cols.len() > a.len() {
        return Err("too many PNG columns");
    }
    for k in 0..duckdb_data_chunk_get_size(chunk) as usize {
        for (j, &(id, p, m)) in cols.iter().enumerate() {
            if !m.is_null() && !duckdb_validity_row_is_valid(m, k as u64) {
                return Err("NULL pixel component");
            }
            macro_rules! val {
                ($t:ty) => {
                    *p.cast::<$t>().add(k) as i64
                };
            }
            a[j] = match id {
                2 => val!(i8),
                3 => val!(i16),
                4 => val!(i32),
                5 => val!(i64),
                6 => val!(u8),
                7 => val!(u16),
                8 => val!(u32),
                9 => i64::try_from(*p.cast::<u64>().add(k)).map_err(|_| "pixel overflow")?,
                _ => return Err("expected integer pixels"),
            };
        }
        action(k, &a[..cols.len()])?
    }
    Ok(())
}
unsafe extern "C" fn sink(i: duckdb_copy_function_sink_info, input: duckdb_data_chunk) {
    let s = &*duckdb_copy_function_sink_get_global_state(i).cast::<Mutex<State>>();
    let mut guard = s.lock().unwrap();
    check!(
        rows(input, |_, r| guard
            .frames
            .as_mut()
            .ok_or("PNG already finished")?
            .put(r)),
        duckdb_copy_function_sink_set_error,
        i
    )
}
unsafe fn save(i: duckdb_copy_function_finalize_info) -> Res<()> {
    let s = &*duckdb_copy_function_finalize_get_global_state(i).cast::<Mutex<State>>();
    let mut guard = s.lock().unwrap();
    guard
        .frames
        .take()
        .ok_or("PNG already finished")?
        .finish()?;
    let bytes = guard.out.0.lock().unwrap();
    let mut ctx = duckdb_copy_function_finalize_get_client_context(i);
    let mut fs = duckdb_client_context_get_file_system(ctx);
    let mut opt = duckdb_create_file_open_options();
    let mut file = null_mut();
    let ok = duckdb_file_open_options_set_flag(opt, duckdb_file_flag_DUCKDB_FILE_FLAG_WRITE, true)
        == 0
        && duckdb_file_open_options_set_flag(opt, duckdb_file_flag_DUCKDB_FILE_FLAG_CREATE, true)
            == 0
        && (cfg!(target_arch = "wasm32")
            || duckdb_file_open_options_set_flag(
                opt,
                duckdb_file_flag_DUCKDB_FILE_FLAG_CREATE_NEW,
                true,
            ) == 0)
        && duckdb_file_system_open(fs, guard.path.as_ptr(), opt, &mut file) == 0;
    let result = if !ok {
        Err("cannot open PNG destination")
    } else {
        let n = duckdb_file_handle_write(file, bytes.as_ptr().cast(), bytes.len() as i64);
        let actual = duckdb_file_handle_size(file);
        let close = duckdb_file_handle_close(file);
        if actual > n && cfg!(target_arch = "wasm32") {
            Err("register an empty output buffer and use USE_TMP_FILE false on DuckDB-Wasm")
        } else if n != bytes.len() as i64 || close != 0 {
            Err("PNG write failed")
        } else {
            Ok(())
        }
    };
    if !file.is_null() {
        duckdb_destroy_file_handle(&mut file)
    }
    duckdb_destroy_file_open_options(&mut opt);
    duckdb_destroy_file_system(&mut fs);
    duckdb_destroy_client_context(&mut ctx);
    result
}
unsafe extern "C" fn finish(i: duckdb_copy_function_finalize_info) {
    check!(save(i), duckdb_copy_function_finalize_set_error, i)
}
/// # Safety
/// Called by DuckDB with a live C extension access table.
///
/// `export_name` (rather than the crate-name convention `#[no_mangle] pub ...
/// duckdb_png::png_init_c_api`) pins the symbol to `png_init_c_api` in every
/// build target. Native builds produce the cdylib rooted at src/lib.rs,
/// while the community-CI Wasm lane builds the same code as an `--example`
/// staticlib (see `wasm_lib.rs`, `Makefile`, and `description.yml`); with a
/// fixed export name the two targets are interchangeable at the C boundary.
#[export_name = "png_init_c_api"]
pub unsafe extern "C" fn png_init_c_api(
    i: duckdb_extension_info,
    a: *const duckdb_extension_access,
) -> bool {
    if !duckdb_rs_extension_api_init(i, a, "v1.5.6").unwrap_or(false) {
        return false;
    }
    let mut conn = null_mut();
    if duckdb_connect(*(*a).get_database.unwrap()(i), &mut conn) != 0 {
        return false;
    }
    let mut f = duckdb_create_copy_function();
    duckdb_copy_function_set_name(f, c"png".as_ptr());
    duckdb_copy_function_set_bind(f, Some(bind));
    duckdb_copy_function_set_global_init(f, Some(init));
    duckdb_copy_function_set_sink(f, Some(sink));
    duckdb_copy_function_set_finalize(f, Some(finish));
    let ok = duckdb_register_copy_function(conn, f) == 0 && register(conn);
    duckdb_destroy_copy_function(&mut f);
    duckdb_disconnect(&mut conn);
    ok
}
