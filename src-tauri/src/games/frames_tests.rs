use super::*;

const HEADER: &str = "os,cpu,gpu,ram,kernel,driver,cpuscheduler\nExample OS,Example CPU,Example GPU,32768,7.0.0,Mesa 99,none\n";
const COLS: &str = "fps,frametime,cpu_load,cpu_power,gpu_load,cpu_temp,gpu_temp,gpu_core_clock,gpu_mem_clock,gpu_vram_used,gpu_power,swap_used,process_rss,cpu_mhz,elapsed\n";

/// `n` rows at a steady frame time (ms), the way MangoHud writes them (other columns made up).
fn rows(n: usize, ft_ms: f64, unit_mul: f64) -> String {
    (0..n).map(|i| format!("{:.1},{:.3},20.0,50.0,60.0,55,60,1800,900,4.0,120.0,0.0,1.5,4200,{}\n", 1000.0 / ft_ms, ft_ms * unit_mul, i * 16_000_000)).collect()
}

fn read(text: &str) -> Option<Stats> {
    let mut a = Acc::default();
    a.read(text.as_bytes());
    a.stats()
}

#[test]
fn a_steady_log_in_milliseconds_gives_its_frame_rate() {
    let s = read(&format!("{HEADER}{COLS}{}", rows(500, 10.0, 1.0))).unwrap();
    assert!((s.fps_avg - 100.0).abs() < 0.1, "{s:?}");
    assert!((s.fps_low1 - 100.0).abs() < 0.1 && (s.frametime_ms_p99 - 10.0).abs() < 0.01);
    assert_eq!(s.rows, 500);
}

#[test]
fn the_unit_is_worked_out_from_the_log_so_microseconds_give_the_same_answer() {
    let ms = read(&format!("{HEADER}{COLS}{}", rows(300, 16.667, 1.0))).unwrap();
    let us = read(&format!("{HEADER}{COLS}{}", rows(300, 16.667, 1000.0))).unwrap();
    assert!((ms.fps_avg - us.fps_avg).abs() < 0.01 && (ms.frametime_ms_p99 - us.frametime_ms_p99).abs() < 0.01, "{ms:?} {us:?}");
    assert!((us.fps_avg - 60.0).abs() < 0.1);
    // nanoseconds too
    let ns = read(&format!("{HEADER}{COLS}{}", rows(300, 16.667, 1_000_000.0))).unwrap();
    assert!((ns.fps_avg - 60.0).abs() < 0.1);
}

#[test]
fn one_percent_low_comes_from_the_99th_percentile_frame_time() {
    // 98 fast frames of 10 ms and 2 slow frames of 40 ms (per hundred): the 99th percentile is a slow one.
    let mut body = String::new();
    for i in 0..1000 {
        let ft = if i % 50 == 0 { 40.0 } else { 10.0 };
        body.push_str(&format!("{:.1},{ft:.3},1,1,1,1,1,1,1,1,1,1,1,1,{i}\n", 1000.0 / ft));
    }
    let s = read(&format!("{HEADER}{COLS}{body}")).unwrap();
    assert!((s.frametime_ms_p99 - 40.0).abs() < 0.01, "{s:?}");
    assert!((s.fps_low1 - 25.0).abs() < 0.01);
    // the average is the mean frame time's rate, not the mean of the rates
    let mean = (980.0 * 10.0 + 20.0 * 40.0) / 1000.0;
    assert!((s.fps_avg as f64 - 1000.0 / mean).abs() < 0.05);
}

#[test]
fn a_version_line_first_and_a_different_column_order_are_fine() {
    let text = format!("v1\n0.8.1\n{HEADER}elapsed,frametime,gpu_load,fps\n");
    let body: String = (0..200).map(|i| format!("{},8.000,70,125.0\n", i * 8_000_000)).collect();
    let s = read(&format!("{text}{body}")).unwrap();
    assert!((s.fps_avg - 125.0).abs() < 0.1, "{s:?}");
}

#[test]
fn garbled_cut_off_and_odd_lines_are_skipped() {
    let mut body = rows(300, 10.0, 1.0);
    body.push_str("not,a,row\n\n,,,,\nabc,def,1\n-5.0,-3.0,1,1,1,1,1,1,1,1,1,1,1,1,1\nNaN,NaN,1,1,1,1,1,1,1,1,1,1,1,1,1\n1e999,1e999,1,1,1,1,1,1,1,1,1,1,1,1,1\n");
    body.push_str("100.0,10.0,20"); // cut off, no newline
    let s = read(&format!("{HEADER}{COLS}{body}")).unwrap();
    assert_eq!(s.rows, 300, "{s:?}");
    // bytes that are not text
    let mut raw = format!("{HEADER}{COLS}{}", rows(100, 10.0, 1.0)).into_bytes();
    raw.extend_from_slice(&[0xff, 0xfe, 0x00, b'\n', 0x80, b'\n']);
    raw.extend_from_slice(rows(100, 10.0, 1.0).as_bytes());
    let mut a = Acc::default();
    a.read(&raw[..]);
    assert_eq!(a.stats().unwrap().rows, 200);
}

#[test]
fn a_very_long_line_is_dropped_without_reading_it_whole() {
    let mut raw = format!("{HEADER}{COLS}{}", rows(100, 10.0, 1.0)).into_bytes();
    raw.extend(std::iter::repeat_n(b'x', 5_000_000));
    raw.push(b'\n');
    raw.extend_from_slice(rows(100, 10.0, 1.0).as_bytes());
    let mut a = Acc::default();
    a.read(&raw[..]);
    assert_eq!(a.stats().unwrap().rows, 200);
}

#[test]
fn too_few_rows_or_no_header_give_nothing() {
    assert!(read(&format!("{HEADER}{COLS}{}", rows(10, 10.0, 1.0))).is_none());
    assert!(read("").is_none());
    assert!(read(&rows(500, 10.0, 1.0)).is_none(), "rows with no line naming the columns");
    assert!(read(&format!("{HEADER}{COLS}")).is_none());
    assert!(read("a\nb\nc\n").is_none());
}

#[test]
fn a_log_with_only_one_of_the_two_columns_is_read_with_it() {
    let fps_only: String = (0..200).map(|_| "50.0,3\n".to_string()).collect();
    let s = read(&format!("fps,elapsed\n{fps_only}")).unwrap();
    assert!((s.fps_avg - 50.0).abs() < 0.1 && (s.frametime_ms_p99 - 20.0).abs() < 0.01, "{s:?}");
    let ft_only: String = (0..200).map(|_| "4000.0\n".to_string()).collect();
    let s = read(&format!("frametime\n{ft_only}")).unwrap();
    assert!((s.fps_avg - 250.0).abs() < 0.1, "microseconds, by their size: {s:?}");
    let ft_ms: String = (0..200).map(|_| "20.0\n".to_string()).collect();
    assert!((read(&format!("frametime\n{ft_ms}")).unwrap().fps_avg - 50.0).abs() < 0.1);
}

#[test]
fn the_row_cap_holds_and_says_so() {
    let mut a = Acc::default();
    let header = b"fps,frametime\n".to_vec();
    struct Endless(Vec<u8>, usize);
    impl Read for Endless {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.1 < self.0.len() {
                let n = buf.len().min(self.0.len() - self.1);
                buf[..n].copy_from_slice(&self.0[self.1..self.1 + n]);
                self.1 += n;
                return Ok(n);
            }
            let row = b"100.0,10.0\n";
            let n = (buf.len() / row.len()) * row.len();
            for c in buf[..n].chunks_mut(row.len()) {
                c.copy_from_slice(row);
            }
            Ok(n)
        }
    }
    a.read(Endless(header, 0));
    assert!(a.capped && a.rows() == MAX_ROWS, "{} rows", a.rows());
    assert!((a.stats().unwrap().fps_avg - 100.0).abs() < 0.1);
}

#[test]
fn only_mangohud_names_are_logs() {
    assert_eq!(log_name("hl2_linux_2026-12-10_21-04-55.csv"), Some(false));
    assert_eq!(log_name("wine-Game_2026-12-10_21-04-55.csv"), Some(false));
    assert_eq!(log_name("hl2_linux_2026-12-10_21-04-55_summary.csv"), Some(true));
    for bad in ["notes.csv", "a_2026-12-10_21-04-55.txt", "_2026-12-10_21-04-55.csv", "x_2026-12-10_21-04-5.csv", "x_2026-12-10-21-04-55.csv", "x_2026-1a-10_21-04-55.csv", "../x_2026-12-10_21-04-55.csv.bak", ""] {
        assert!(log_name(bad).is_none() || bad.starts_with("../") && log_name(bad).is_none(), "{bad}");
    }
}

#[test]
fn listing_and_deleting_touch_only_mangohud_named_regular_files() {
    use std::os::unix::fs::symlink;
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("steam_1");
    std::fs::create_dir_all(&dir).unwrap();
    let log = dir.join("g_2026-12-10_21-04-55.csv");
    let sum = dir.join("g_2026-12-10_21-04-55_summary.csv");
    let other = dir.join("notes.csv");
    let precious = d.path().join("precious.txt");
    for p in [&log, &sum, &other, &precious] {
        std::fs::write(p, "x").unwrap();
    }
    symlink(&precious, dir.join("l_2026-12-10_21-04-55.csv")).unwrap();
    let found = list_logs(&dir);
    assert_eq!(found.len(), 1, "no summary, no foreign name, no link: {found:?}");
    delete_log(&dir, &found[0]);
    assert!(!log.exists() && !sum.exists(), "the log and its summary go");
    assert!(other.exists() && precious.exists(), "nothing else does");
    // a path that is not directly in the folder is refused
    let stray = Found { path: d.path().join("g_2026-12-10_21-04-55.csv"), mtime_s: 0, stamp_s: 0 };
    std::fs::write(&stray.path, "x").unwrap();
    delete_log(&dir, &stray);
    assert!(stray.path.exists());
    let link = Found { path: dir.join("l_2026-12-10_21-04-55.csv"), mtime_s: 0, stamp_s: 0 };
    delete_log(&dir, &link);
    assert!(precious.exists(), "a link is not followed");
}

#[test]
fn logs_older_than_a_week_are_swept_and_others_stay() {
    let d = tempfile::tempdir().unwrap();
    let a = d.path().join("g1");
    std::fs::create_dir_all(&a).unwrap();
    let old = a.join("g_2026-12-01_10-00-00.csv");
    let keep = a.join("notes.csv");
    std::fs::write(&old, "x").unwrap();
    std::fs::write(&keep, "x").unwrap();
    std::fs::write(d.path().join("loose_2026-12-01_10-00-00.csv"), "x").unwrap();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    assert_eq!(sweep(d.path(), now), 0, "fresh files stay");
    assert_eq!(sweep(d.path(), now + SWEEP_AFTER_S + 10), 1);
    assert!(!old.exists() && keep.exists(), "only MangoHud-named files, only inside a game folder");
    assert!(d.path().join("loose_2026-12-01_10-00-00.csv").exists());
    assert_eq!(sweep(&d.path().join("missing"), now), 0);
}

#[test]
fn several_files_of_one_session_are_one_set_of_numbers() {
    let d = tempfile::tempdir().unwrap();
    let (a, b) = (d.path().join("a.csv"), d.path().join("b.csv"));
    std::fs::write(&a, format!("{COLS}{}", rows(200, 10.0, 1.0))).unwrap();
    std::fs::write(&b, format!("{COLS}{}", rows(200, 20.0, 1.0))).unwrap();
    let s = stats_of_files(&[a, b, d.path().join("missing.csv")]).unwrap();
    assert_eq!(s.rows, 400);
    assert!((s.frametime_ms_p99 - 20.0).abs() < 0.01);
}

const UTC: fn(i64) -> i64 = |_| 0;
const PLUS2: fn(i64) -> i64 = |_| 7200;

#[test]
fn the_log_start_is_read_from_the_file_name_in_local_time() {
    // 2026-12-10 21:00:00 UTC is 1_796_936_400
    assert_eq!(log_stamp("Racer_2026-12-10_21-00-00.csv", &UTC), Some(1_796_936_400));
    assert_eq!(log_stamp("wine-Racer_2026-12-10_21-00-00.csv", &PLUS2), Some(1_796_936_400 - 7200));
    assert_eq!(log_stamp("a_b_2026-12-10_21-00-00_summary.csv", &UTC), Some(1_796_936_400), "the summary file has the same stamp");
    assert_eq!(log_stamp("Racer_2026-13-10_21-00-00.csv", &UTC), None, "month 13");
    assert_eq!(log_stamp("Racer_2026-12-10_25-00-00.csv", &UTC), None, "hour 25");
    assert_eq!(log_stamp("notes.csv", &UTC), None);
}

#[test]
fn logs_carry_their_own_start_and_are_listed_oldest_start_first() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("g_2026-12-10_22-00-00.csv"), "x").unwrap();
    std::fs::write(d.path().join("g_2026-12-10_21-00-00.csv"), "x").unwrap();
    let v = list_logs_with(d.path(), &UTC);
    assert_eq!(v.iter().map(|f| f.stamp_s).collect::<Vec<_>>(), vec![1_796_936_400, 1_796_940_000]);
}
