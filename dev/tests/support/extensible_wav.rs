//! Generated PCM16 impulses; no personal media or native encoder is involved.
pub fn pcm16(channels: u16, mask: u32) -> Vec<u8> {
    let frames = 256u32;
    let align = channels * 2;
    let payload = frames * u32::from(align);
    let mut bytes = b"RIFF\0\0\0\0WAVEfmt \x28\0\0\0".to_vec();
    bytes.extend_from_slice(&65534u16.to_le_bytes());
    bytes.extend_from_slice(&channels.to_le_bytes());
    bytes.extend_from_slice(&44_100u32.to_le_bytes());
    bytes.extend_from_slice(&(44_100 * u32::from(align)).to_le_bytes());
    bytes.extend_from_slice(&align.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(&22u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(&mask.to_le_bytes());
    bytes.extend_from_slice(b"\x01\0\0\0\0\0\x10\0\x80\0\0\xaa\0\x38\x9b\x71");
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&payload.to_le_bytes());
    for frame in 0..frames {
        for channel in 0..channels {
            let value: i16 = if frame == 8 + u32::from(channel) * 16 {
                if channel == 0 { 16384 } else { -8192 }
            } else {
                0
            };
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    let size = bytes.len() as u32 - 8;
    bytes[4..8].copy_from_slice(&size.to_le_bytes());
    bytes
}
