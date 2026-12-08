#![forbid(unsafe_code)]
//! SigmaOS-eevdf — EEVDF (Earliest Eligible Virtual Deadline First)
//! scheduler statistics.
//!
//! Parses /proc/sched_debug vruntime/exec_start/deadline fields and
//! reports per-task scheduling latency estimates.

use std::collections::BTreeMap;

#[derive(Debug, Clone)]
pub struct Task {
    pub comm: String,
    pub pid: u32,
    pub vruntime_ns: u64,
    pub exec_start_ns: u64,
    pub sum_exec_runtime_ns: u64,
    pub nr_switches: u64,
    pub load_weight: u64,
    pub policy: String,
    pub rt_priority: i32,
}

/// Parse one sched_debug task block (separated by blank lines).
/// Lines are "key value" pairs, possibly wrapped.
pub fn parse_task_block(text: &str) -> Option<Task> {
    let mut t = Task {
        comm: String::new(),
        pid: 0,
        vruntime_ns: 0,
        exec_start_ns: 0,
        sum_exec_runtime_ns: 0,
        nr_switches: 0,
        load_weight: 0,
        policy: String::new(),
        rt_priority: 0,
    };
    let mut seen = false;
    for line in text.lines() {
        let l = line.trim();
        if l.is_empty() {
            continue;
        }
        // header: "comm (pid, #threads: N)" or "task-name (pid,..."
        if let Some(open) = l.find('(') {
            if l[..open]
                .trim()
                .chars()
                .all(|c| !c.is_ascii_digit() || c == ' ')
            {
                // could be comm header
            }
        }
        if l.contains("(") && l.contains("#threads") {
            // "swapper/0 (0, #threads: 1)"
            let name = l.split('(').next().unwrap_or("").trim();
            t.comm = name.to_string();
            if let Some(pid_s) = l.split('(').nth(1).and_then(|s| s.split(',').next()) {
                t.pid = pid_s.trim().parse().unwrap_or(0);
            }
            seen = true;
            continue;
        }
        // "se.vruntime                                     :      123.456"
        if let Some((k, v)) = l.split_once(':') {
            let key = k.trim();
            let val_str = v.split_whitespace().next().unwrap_or("0");
            // values are float seconds → ns
            let val_f: f64 = val_str.parse().unwrap_or(0.0);
            let val_ns = (val_f * 1e9) as u64;
            match key {
                "se.vruntime" => t.vruntime_ns = val_ns,
                "se.exec_start" => t.exec_start_ns = val_ns,
                "se.sum_exec_runtime" => t.sum_exec_runtime_ns = val_ns,
                "nr_switches" => t.nr_switches = val_str.parse().unwrap_or(0),
                "se.load.weight" => t.load_weight = val_str.parse().unwrap_or(0),
                "policy" => t.policy = val_str.to_string(),
                "rt_priority" => t.rt_priority = val_str.parse().unwrap_or(0),
                _ => {}
            }
            seen = true;
        }
    }
    if seen && !t.comm.is_empty() {
        Some(t)
    } else {
        None
    }
}

/// Parse full sched_debug output → tasks.
pub fn parse_sched_debug(text: &str) -> Vec<Task> {
    let mut out = Vec::new();
    // task blocks separated by blank lines within each CPU section
    let mut cur = String::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            if !cur.is_empty() {
                if let Some(t) = parse_task_block(&cur) {
                    out.push(t);
                }
                cur.clear();
            }
        } else {
            cur.push_str(line);
            cur.push('\n');
        }
    }
    if !cur.is_empty() {
        if let Some(t) = parse_task_block(&cur) {
            out.push(t);
        }
    }
    out
}

/// Eligible time estimate: now - exec_start (ns). Lower = more
/// overdue under EEVDF.
pub fn eligible_overdue(t: &Task, now_ns: u64) -> i64 {
    if t.exec_start_ns == 0 {
        return 0;
    }
    now_ns as i64 - t.exec_start_ns as i64
}

/// Rank tasks by vruntime (EEVDF picks smallest lag). Returns
/// indices sorted ascending vruntime.
pub fn rank_by_vruntime(tasks: &[Task]) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..tasks.len()).collect();
    idx.sort_by_key(|&i| tasks[i].vruntime_ns);
    idx
}

/// Histogram of vruntime spread.
pub fn vruntime_spread(tasks: &[Task]) -> Option<(u64, u64)> {
    if tasks.is_empty() {
        return None;
    }
    let min = tasks.iter().map(|t| t.vruntime_ns).min().unwrap();
    let max = tasks.iter().map(|t| t.vruntime_ns).max().unwrap();
    Some((min, max))
}

/// Policy histogram.
pub fn policy_histogram(tasks: &[Task]) -> BTreeMap<String, usize> {
    let mut m = BTreeMap::new();
    for t in tasks {
        *m.entry(t.policy.clone()).or_insert(0) += 1;
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_task_block_basic() {
        let t = "myapp (1234, #threads: 3)\nse.vruntime                    :       10.500\n\
                 se.exec_start                    :      100.250\n\
                 se.sum_exec_runtime              :        5.000\n\
                 nr_switches                      :       42\n\
                 se.load.weight                   :     1024\n\
                 policy                           :        0\n\
                 rt_priority                      :        0\n";
        let task = parse_task_block(t).unwrap();
        assert_eq!(task.comm, "myapp");
        assert_eq!(task.pid, 1234);
        assert_eq!(task.vruntime_ns, 10_500_000_000);
        assert_eq!(task.nr_switches, 42);
    }

    #[test]
    fn parse_full_debug() {
        let t = "CPU#0\nswapper/0 (0, #threads: 1)\nse.vruntime : 0.0\n\n\
                 myapp (5, #threads: 1)\nse.vruntime : 1.0\n";
        let v = parse_sched_debug(t);
        assert_eq!(v.len(), 2);
        assert_eq!(v[1].comm, "myapp");
    }

    #[test]
    fn rank_and_spread() {
        let tasks = vec![
            Task {
                comm: "a".into(),
                pid: 1,
                vruntime_ns: 300,
                exec_start_ns: 0,
                sum_exec_runtime_ns: 0,
                nr_switches: 0,
                load_weight: 0,
                policy: String::new(),
                rt_priority: 0,
            },
            Task {
                comm: "b".into(),
                pid: 2,
                vruntime_ns: 100,
                exec_start_ns: 0,
                sum_exec_runtime_ns: 0,
                nr_switches: 0,
                load_weight: 0,
                policy: String::new(),
                rt_priority: 0,
            },
        ];
        let r = rank_by_vruntime(&tasks);
        assert_eq!(r[0], 1); // b has lower vruntime
        assert_eq!(vruntime_spread(&tasks), Some((100, 300)));
    }
}
