// SPDX-License-Identifier: AGPL-3.0-only
pub fn prepare(
    data: &mut Vec<u8>,
    hevc: bool,
    headers: &mut Vec<u8>,
) -> Result<bool, &'static str> {
    let mut keyframe = false;
    let mut slice = false;
    // Wave4 includes VPS/SPS/PPS only at stream start. Repeat the cached
    // parameter sets on later random-access frames for late joiners.
    let mut has_vps = false;
    for (offset, nal) in data
        .windows(4)
        .enumerate()
        .filter(|(_, v)| v[..3] == [0, 0, 1])
    {
        if hevc {
            let kind = (nal[3] >> 1) & 63;
            has_vps |= kind == 32;
            if kind <= 31 {
                slice = true;
                keyframe = (16..=21).contains(&kind);
                if has_vps {
                    let end = if offset > 0 && data[offset - 1] == 0 {
                        offset - 1
                    } else {
                        offset
                    };
                    *headers = data[..end].to_vec();
                }
                break;
            }
        } else if matches!(nal[3] & 31, 1 | 5) {
            slice = true;
            keyframe = nal[3] & 31 == 5;
            break;
        }
    }
    if !slice {
        return Err("expected Annex B video slice");
    }
    if hevc && keyframe && !has_vps {
        if headers.is_empty() {
            return Err("missing HEVC parameter sets");
        }
        *data = [headers.as_slice(), data.as_slice()].concat();
    }
    Ok(keyframe)
}

#[cfg(test)]
mod tests {
    use super::prepare;
    #[test]
    fn late_join_and_codec_switch() {
        let prefix = vec![0, 0, 0, 1, 64, 1, 0, 0, 1, 66, 1, 0, 0, 0, 1, 68, 1];
        let mut first = prefix.clone();
        first.extend([0, 0, 0, 1, 38, 1, 123]);
        let mut headers = Vec::new();
        assert_eq!(prepare(&mut first, true, &mut headers), Ok(true));
        assert_eq!(headers, prefix);
        let mut idr = vec![0, 0, 1, 70, 1, 0, 0, 1, 38, 1, 123];
        assert_eq!(prepare(&mut idr, true, &mut headers), Ok(true));
        assert!(idr.starts_with(&prefix));
        assert_eq!(
            prepare(&mut vec![0, 0, 1, 2, 1], true, &mut headers),
            Ok(false)
        );
        let mut avc = vec![0, 0, 1, 0x65, 1];
        assert_eq!(prepare(&mut avc, false, &mut headers), Ok(true));
        assert_eq!(avc.len(), 5);
        assert!(prepare(&mut vec![0, 0, 1, 38, 1], true, &mut vec![]).is_err());
        assert!(prepare(&mut vec![0, 0, 1, 64, 1], true, &mut headers).is_err());
    }
}
