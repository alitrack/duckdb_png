use std::io::Write;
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
