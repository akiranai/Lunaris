//! Which temperature a fan "sits next to": a guess from the fan's own name, never a fact.
//! A fan named for the processor, a pump or a liquid cooler goes with the processor, one named
//! for the graphics card with the graphics card, every other one with the hottest part.

use serde::Serialize;

/// The temperatures a pairing can name.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Temps {
    pub cpu: Option<f32>,
    /// The main graphics card: its name and temperature.
    pub gpu: Option<(String, f32)>,
    /// The hottest part of all: its name and temperature.
    pub hottest: Option<(String, f32)>,
    /// The hottest drive or memory module.
    pub others: Option<(String, f32)>,
}

/// What a fan sits next to. `kind` is "processor", "graphics" or "hottest"; `name` is for people.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Follows {
    pub kind: &'static str,
    pub name: String,
    pub temp_c: f32,
}

fn words(label: &str) -> Vec<String> {
    label.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect()
}

/// The fan's name says that it is a graphics card's.
pub fn is_graphics(label: &str) -> bool {
    words(label).iter().any(|w| ["gpu", "vga", "video"].contains(&w.as_str()))
}

/// The fan's name says that it cools the processor.
pub fn is_processor(label: &str) -> bool {
    words(label).iter().any(|w| ["cpu", "pump", "aio", "processor"].contains(&w.as_str()))
}

/// Pure. None when the part the name points to has no temperature (nothing is guessed instead).
pub fn pair(label: &str, t: &Temps) -> Option<Follows> {
    let w = words(label);
    let has = |names: &[&str]| w.iter().any(|x| names.contains(&x.as_str()));
    if is_processor(label) {
        return t.cpu.map(|c| Follows { kind: "processor", name: "the processor".into(), temp_c: c });
    }
    if has(&["gpu"]) {
        return t.gpu.as_ref().map(|(n, c)| Follows { kind: "graphics", name: n.clone(), temp_c: *c });
    }
    t.hottest.as_ref().map(|(n, c)| Follows { kind: "hottest", name: n.clone(), temp_c: *c })
}

/// The temperatures of one reading, for pairing.
pub fn temps_of(s: &super::Sample) -> Temps {
    let gpu = s.gpus.iter().find(|g| g.kind == super::gpu::GpuKind::Discrete).or_else(|| s.gpus.first()).and_then(|g| g.temp_c.map(|t| (g.name.clone(), t)));
    let mut all: Vec<(String, f32)> = Vec::new();
    if let Some(c) = s.cpu.temp_c {
        all.push(("the processor".into(), c));
    }
    for g in &s.gpus {
        if let Some(t) = g.temp_c {
            all.push((g.name.clone(), t));
        }
    }
    let parts = all.len();
    for d in &s.drives {
        if let Some(t) = d.temp_c {
            all.push((d.model.clone().unwrap_or_else(|| d.device.clone()), t));
        }
    }
    for t in s.mem.stick_temps_c.iter().copied() {
        all.push(("the memory".into(), t));
    }
    let top = |of: &[(String, f32)]| of.iter().filter(|(_, t)| t.is_finite()).cloned().reduce(|a, b| if b.1 > a.1 { b } else { a });
    Temps { cpu: s.cpu.temp_c.filter(|c| c.is_finite()), gpu: gpu.filter(|(_, t)| t.is_finite()), hottest: top(&all), others: top(&all[parts..]) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temps() -> Temps {
        Temps { cpu: Some(68.0), gpu: Some(("Example Card".into(), 55.0)), hottest: Some(("Example SSD".into(), 71.0)), others: Some(("Example SSD".into(), 71.0)) }
    }

    #[test]
    fn processor_pump_and_liquid_cooler_names_go_with_the_processor() {
        for l in ["CPU Fan", "cpu_fan", "CPU_OPT", "Pump", "AIO Pump", "aio", "Processor fan"] {
            let f = pair(l, &temps()).unwrap();
            assert_eq!((f.kind, f.temp_c), ("processor", 68.0), "{l}");
        }
    }

    #[test]
    fn graphics_names_go_with_the_graphics_card() {
        let f = pair("GPU Fan", &temps()).unwrap();
        assert_eq!((f.kind, f.name.as_str(), f.temp_c), ("graphics", "Example Card", 55.0));
        assert!(is_graphics("gpu_fan") && is_graphics("Video Fan") && !is_graphics("Fan 1") && !is_graphics("CPU Fan"));
    }

    #[test]
    fn every_other_fan_goes_with_the_hottest_part() {
        for l in ["Fan 2", "Case Fan 1", "SYS_FAN3", "Rear exhaust"] {
            let f = pair(l, &temps()).unwrap();
            assert_eq!((f.kind, f.name.as_str(), f.temp_c), ("hottest", "Example SSD", 71.0), "{l}");
        }
    }

    #[test]
    fn a_word_only_counts_whole_so_no_accidental_pairings() {
        // "aio" inside another word, "gpus"-like words and "cpus" are not names the rule knows.
        for l in ["Radiator Fan", "Maio fan", "Gpuish", "pumpkin"] {
            assert_eq!(pair(l, &temps()).unwrap().kind, "hottest", "{l}");
        }
    }

    #[test]
    fn a_missing_temperature_gives_no_pairing_rather_than_another_guess() {
        let none = Temps::default();
        assert!(pair("CPU Fan", &none).is_none());
        assert!(pair("GPU Fan", &none).is_none());
        assert!(pair("Fan 1", &none).is_none());
        let no_cpu = Temps { cpu: None, ..temps() };
        assert!(pair("CPU Fan", &no_cpu).is_none());
        assert_eq!(pair("Fan 1", &no_cpu).unwrap().kind, "hottest");
    }
}
