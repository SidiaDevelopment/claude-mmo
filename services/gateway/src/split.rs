//! Splits one `MoveUpdate` into datagrams that fit a connection.

use bytes::Bytes;
use protocol::{CodecError, EntityMove, MoveUpdate, ServerDatagram};

/// Every part repeats `tick` and `ack` and decodes on its own. Entities are
/// kept in order. If not even one entity fits next to the header, the
/// entities are dropped (movement is unreliable anyway).
pub fn split(update: MoveUpdate, max_size: usize) -> Result<Vec<Bytes>, CodecError> {
    let MoveUpdate {
        tick,
        ack,
        entities,
    } = update;
    if ack.is_none() && entities.is_empty() {
        return Ok(Vec::new());
    }
    let encode = |entities: Vec<EntityMove>| {
        protocol::encode(&ServerDatagram::Move(MoveUpdate {
            tick,
            ack,
            entities,
        }))
        .map(Bytes::from)
    };
    let empty = encode(Vec::new())?;
    // The entity count is a varint: 1 byte in `empty`, at most 3 for the
    // up to 65535 bytes of a datagram.
    let room = max_size.saturating_sub(empty.len() + 2);

    let mut parts = Vec::new();
    let mut part = Vec::new();
    let mut used = 0;
    for entity in entities {
        let size = protocol::encode(&entity)?.len();
        if size > room {
            continue;
        }
        if used + size > room {
            parts.push(encode(std::mem::take(&mut part))?);
            used = 0;
        }
        used += size;
        part.push(entity);
    }
    if !part.is_empty() {
        parts.push(encode(part)?);
    } else if parts.is_empty() && ack.is_some() && empty.len() <= max_size {
        parts.push(empty);
    }
    Ok(parts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::{EntityId, MoveAck, Vec3};

    fn update(count: u32, ack: bool) -> MoveUpdate {
        MoveUpdate {
            tick: 4_000_000_000,
            ack: ack.then_some(MoveAck {
                input_seq: u32::MAX,
                position: Vec3::new(1.0, 2.0, 3.0),
            }),
            entities: (0..count)
                .map(|i| EntityMove {
                    id: EntityId(i.wrapping_mul(2_654_435_761)),
                    position: Vec3::new(i as f32, 0.0, -1.0),
                    yaw: 1.5,
                })
                .collect(),
        }
    }

    #[test]
    fn parts_fit_and_together_are_the_original() {
        for max in [60, 100, 1162, 1200, 1400, 65_000] {
            for count in [0, 1, 2, 53, 200, 5000] {
                let original = update(count, true);
                let parts = split(original.clone(), max).unwrap();
                let mut entities = Vec::new();
                for part in &parts {
                    assert!(part.len() <= max, "{} > {max}", part.len());
                    let ServerDatagram::Move(m) = protocol::decode(part).unwrap();
                    assert_eq!((m.tick, m.ack), (original.tick, original.ack));
                    entities.extend(m.entities);
                }
                assert_eq!(entities, original.entities, "max {max}, count {count}");
                assert!(!parts.is_empty());
            }
        }
    }

    #[test]
    fn datagrams_are_well_filled() {
        let original = update(1000, false);
        let total = protocol::encode(&original).unwrap().len();
        let parts = split(original, 1200).unwrap();
        assert!(
            parts.len() <= total / 1200 + 2,
            "{} parts for {total} bytes",
            parts.len()
        );
    }

    #[test]
    fn nothing_to_say_and_tiny_limits() {
        assert_eq!(split(update(0, false), 1200).unwrap(), Vec::<Bytes>::new());
        for max in 0..60 {
            for part in split(update(5, true), max).unwrap() {
                assert!(part.len() <= max);
            }
        }
    }
}
