#![forbid(unsafe_code)]
// SPDX-License-Identifier: GPL-3.0-or-later
//! sigmaos-eevdf — EEVDF scheduler stats CLI.
//!
//! Usage: sigmaos-eevdf sched-debug [file] | sigmaos-eevdf top [n]
//! Env SIGMAOS_SCHED_DEBUG overrides /proc/sched_debug, SIGMAOS_PROC.

use eevdf as lib;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        eprintln!("usage: sigmaos-eevdf <sched-debug|top> [file|n]");
        return ExitCode::from(2);
    }
    match args[1].as_str() {
        "sched-debug" => {
            let text = if let Some(f) = args.get(2) {
                match std::fs::read_to_string(f) {
                    Ok(t) => t,
                    Err(e) => {
                        eprintln!("{f}: {e}");
                        return ExitCode::FAILURE;
                    }
                }
            } else {
                let p = std::env::var("SIGMAOS_SCHED_DEBUG")
                    .unwrap_or_else(|_| "/proc/sched_debug".into());
                match std::fs::read_to_string(&p) {
                    Ok(t) => t,
                    Err(e) => {
                        eprintln!("{p}: {e} (root required?)");
                        return ExitCode::FAILURE;
                    }
                }
            };
            let tasks = lib::parse_sched_debug(&text);
            println!("{} task(s)", tasks.len());
            if let Some((min, max)) = lib::vruntime_spread(&tasks) {
                println!("vruntime spread: {min}..{max} ns");
            }
            for (k, n) in lib::policy_histogram(&tasks) {
                println!("policy {k}: {n}");
            }
            ExitCode::SUCCESS
        }
        "top" => {
            let n: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(10);
            let text = match std::fs::read_to_string("/proc/sched_debug") {
                Ok(t) => t,
                Err(e) => {
                    eprintln!("/proc/sched_debug: {e} (root required?)");
                    return ExitCode::FAILURE;
                }
            };
            let tasks = lib::parse_sched_debug(&text);
            let rank = lib::rank_by_vruntime(&tasks);
            println!("top {n} by lowest vruntime (most overdue under EEVDF):");
            for &i in rank.iter().take(n) {
                let t = &tasks[i];
                println!(
                    "  {:<20} pid {:<7} vruntime={:.3}ms switches={}",
                    t.comm,
                    t.pid,
                    t.vruntime_ns as f64 / 1e6,
                    t.nr_switches
                );
            }
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("usage: sigmaos-eevdf <sched-debug|top> [file|n]");
            ExitCode::from(2)
        }
    }
}
