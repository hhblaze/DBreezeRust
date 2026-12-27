use super::{Net8VectorTableParameters, Node, to_index, vector_node};
use crate::{DBreezeEngine, Result};

#[test]
fn selection_applies_to_the_first_graph_and_after_reopen() -> Result<()> {
    for heuristic in [false, true] {
        let p = Net8VectorTableParameters::<f32> {
            neighbour_selection: i32::from(heuristic),
            quantity_of_logical_processors_to_compute: 1,
            ..Default::default()
        };
        let db = DBreezeEngine::memory()?;
        for reopen in [false, true] {
            let name = if reopen { "reopen" } else { "first" };
            let mut rows: Vec<_> = (1..=31)
                .map(|id| (id, vec![1., id as f32 * 0.01]))
                .collect();
            rows.push((32, vec![0., -1.]));
            if !reopen {
                rows.push((33, vec![1., 0.]));
            }
            let mut tx = db.get_transaction()?;
            tx.vectors_insert_net8(name, Some(&mut rows), Some(&p))?;
            tx.commit()?;
            if reopen {
                drop(tx);
                tx = db.get_transaction()?;
                assert_eq!(tx.vectors_count_net8(name, Some(&p), false)?, 32);
                tx.vectors_insert_net8::<f32>(name, Some(&mut [(33, vec![1., 0.])]), None)?;
                tx.commit()?;
            }
            assert_eq!(tx.verify_vector_table(name)?.nodes, 33);
            let record = tx
                .select::<_, Vec<u8>>(name, to_index(2, &[&0i32, &32i32])?)?
                .value()?
                .unwrap();
            let links = &Node::unpack(&record, 32)?.0.links[0];
            assert_eq!(links.len(), 30);
            assert_eq!(links.contains(&31), heuristic);
        }
    }
    Ok(())
}

#[test]
fn promotion_edges_survive_pruning_in_both_directions() -> Result<()> {
    for heuristic in [false, true] {
        let db = DBreezeEngine::memory()?;
        let p = Net8VectorTableParameters::<f32> {
            quantity_of_logical_processors_to_compute: 1,
            neighbour_selection: i32::from(heuristic),
            ..Default::default()
        };
        let mut rows: Vec<_> = (0..257)
            .map(|id| {
                let mut state = id as u32 + 11;
                let v = (0..7)
                    .map(|_| {
                        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                        ((state >> 16) as i32 - 32768) as f32
                    })
                    .collect::<Vec<_>>();
                (id - 10, v)
            })
            .collect();
        let mut t = db.get_transaction()?;
        t.vectors_insert_net8("v", Some(&mut rows), Some(&p))?;
        t.commit()?;
        drop(t);
        let t = db.get_transaction()?;
        let view = t.read("v")?;
        let mut entry = 0;
        let mut levels = 1;
        let mut directions = 0;
        for i in 0..257 {
            let node = vector_node(&view, 0, i)?;
            let required = |node: &Node, peer: usize| {
                node.links[0].contains(&peer)
                    && node
                        .protected
                        .iter()
                        .any(|(l, set)| *l == 0 && set.contains(&peer))
            };
            for (level, peers) in &node.protected {
                directions += peers.len();
                assert!(peers.iter().all(|peer| {
                    node.links[*level]
                        .iter()
                        .filter(|other| *other == peer)
                        .count()
                        == 1
                }));
            }
            if node.links.len() > levels {
                assert!(required(&node, entry));
                assert!(required(&vector_node(&view, 0, entry)?, i));
                entry = i;
                levels = node.links.len();
            }
        }
        assert_eq!((entry, directions), (193, 4));
    }
    Ok(())
}
