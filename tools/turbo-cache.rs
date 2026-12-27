use dbreeze::{
    DBreezeEngine, Result,
    data_types::to_index,
    vector::{Net8TurboQuantParams as Quant, Net8VectorTableParameters as Options},
};
use std::time::Instant;

#[cfg(measure_alloc)]
use bench_alloc::allocated;
#[cfg(not(measure_alloc))]
fn allocated() -> usize {
    0
}

fn run(scenario: &str, pass: i32) -> Result<()> {
    const COUNT: usize = 36;
    let db = DBreezeEngine::memory()?;
    let tables: Vec<_> = (0..COUNT).map(|i| format!("turbo{i}")).collect();
    let mut rows = [(
        1,
        (0..128).map(|i| (i % 23 - 11) as f32).collect::<Vec<_>>(),
    )];
    let params: Vec<_> = (0..COUNT as i32)
        .map(|i| {
            let p = Options::<f32> {
                quantity_of_logical_processors_to_compute: 1,
                ..Default::default()
            };
            p.turbo_quant.as_ref().unwrap().set(Quant {
                mode: if scenario == "modes" && i % 2 == 0 {
                    1
                } else {
                    2
                },
                bit_width: if scenario == "modes" { 1 + i % 8 } else { 4 },
                random_seed: -561
                    + match scenario {
                        "churn" => i,
                        "pair" => i % 2,
                        _ => 0,
                    },
            });
            p
        })
        .collect();
    let mut times = [0u128; COUNT];
    let bytes = allocated();
    let started = Instant::now();
    for i in 0..COUNT {
        let start = Instant::now();
        {
            let mut tx = db.get_transaction()?;
            tx.vectors_insert_net8(&tables[i], Some(&mut rows), Some(&params[i]))?;
            tx.commit()?;
        }
        times[i] = start.elapsed().as_nanos();
    }
    let elapsed = started.elapsed().as_nanos();
    let bytes = allocated() - bytes;
    times.sort_unstable();
    let read = db.get_transaction()?;
    let mut checksum = 0u64;
    for i in 0..COUNT {
        let prefix = if params[i].turbo_quant.as_ref().unwrap().get().mode == 1 {
            6
        } else {
            7
        };
        let raw = read
            .select::<_, Vec<u8>>(&tables[i], to_index(prefix, &[&1i64])?)?
            .value()?
            .unwrap();
        for b in raw {
            checksum = checksum.wrapping_mul(31).wrapping_add(b as u64);
        }
    }
    println!(
        "{scenario},{pass},{COUNT},{elapsed},{},{},{},{bytes},{checksum}",
        times[17], times[34], times[35]
    );
    Ok(())
}
fn main() -> Result<()> {
    for scenario in ["stable", "modes", "pair", "churn"] {
        for pass in 0..=5 {
            run(scenario, pass)?;
        }
    }
    Ok(())
}
