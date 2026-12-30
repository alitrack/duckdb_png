mod aggregate;
mod image;
use image::*;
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
#[no_mangle]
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
    let ok = duckdb_register_copy_function(conn, f) == 0 && aggregate::register(conn);
    duckdb_destroy_copy_function(&mut f);
    duckdb_disconnect(&mut conn);
    ok
}
