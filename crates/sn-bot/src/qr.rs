use flate2::Crc;
use flate2::write::ZlibEncoder;
use qrcodegen::{QrCode, QrCodeEcc};
use std::io::Write;

const BORDER: i32 = 4;
const SCALE: i32 = 14;

pub fn png(text: &str) -> Option<Vec<u8>> {
    let code = QrCode::encode_text(text, QrCodeEcc::Medium).ok()?;
    let modules = code.size() + BORDER * 2;
    let side = u32::try_from(modules * SCALE).ok()?;
    let mut raw = Vec::with_capacity(side as usize * (side as usize + 1));
    for y in 0..modules {
        let mut line = vec![0u8];
        for x in 0..modules {
            let shade = if code.get_module(x - BORDER, y - BORDER) {
                0
            } else {
                255
            };
            line.extend(std::iter::repeat_n(shade, SCALE as usize));
        }
        for _ in 0..SCALE {
            raw.extend_from_slice(&line);
        }
    }
    let mut packed = ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    packed.write_all(&raw).ok()?;
    let packed = packed.finish().ok()?;
    let mut head = Vec::with_capacity(13);
    head.extend(side.to_be_bytes());
    head.extend(side.to_be_bytes());
    head.extend([8, 0, 0, 0, 0]);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, b"IHDR", &head)?;
    chunk(&mut out, b"IDAT", &packed)?;
    chunk(&mut out, b"IEND", &[])?;
    Some(out)
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], body: &[u8]) -> Option<()> {
    out.extend(u32::try_from(body.len()).ok()?.to_be_bytes());
    out.extend(kind);
    out.extend(body);
    let mut crc = Crc::new();
    crc.update(kind);
    crc.update(body);
    out.extend(crc.sum().to_be_bytes());
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn картинка_повторяет_код_и_имеет_белые_поля() {
        let text = format!("https://vpn.example.com/open-app#d{}", "0a".repeat(32));
        let png = png(&text).unwrap();
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        let side = u32::from_be_bytes(png[16..20].try_into().unwrap()) as usize;
        let len = u32::from_be_bytes(png[33..37].try_into().unwrap()) as usize;
        assert_eq!(&png[37..41], b"IDAT");
        let mut raw = Vec::new();
        flate2::read::ZlibDecoder::new(&png[41..41 + len])
            .read_to_end(&mut raw)
            .unwrap();
        assert_eq!(raw.len(), side * (side + 1));
        let code = QrCode::encode_text(&text, QrCodeEcc::Medium).unwrap();
        let modules = code.size() + BORDER * 2;
        assert_eq!(side as i32, modules * SCALE);
        for y in 0..modules {
            for x in 0..modules {
                let at = (y * SCALE + 7) as usize * (side + 1) + 1 + (x * SCALE + 7) as usize;
                let dark = code.get_module(x - BORDER, y - BORDER);
                assert_eq!(raw[at] == 0, dark, "{x}:{y}");
            }
        }
        assert!(super::png(&"я".repeat(5000)).is_none());
    }
}
