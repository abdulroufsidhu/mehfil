//! Running one game's WebAssembly module in a sandbox.
//!
//! The module only sees the host functions its manifest's capabilities grant.
//! Its simulation state is a single memory region, which the platform copies
//! to roll back and hashes to detect desyncs. The game cannot tell any of
//! that is happening.

use mehfil_abi::{DrawCmd, FrameHeader, InitConfig, InputFrame, MatchResult, SkillBar, TextCmd};
use wasmi::{Caller, Config, Engine, Instance, Linker, Memory, Module, Store, TypedFunc};

use crate::extension::Extension;

/// Data the host functions can reach.
#[derive(Default)]
pub struct HostData {
    pub game_id: String,
    pub player_names: Vec<String>,
}

pub struct GameVm {
    store: Store<HostData>,
    memory: Memory,
    init: TypedFunc<(), ()>,
    step: TypedFunc<(), ()>,
    render: TypedFunc<u32, u32>,
    /// Optional: games without results have no high scores.
    result: Option<TypedFunc<u32, u32>>,
    /// Optional: games without skills get the plain dash button.
    skills: Option<TypedFunc<u32, u32>>,
    config_ptr: usize,
    inputs_ptr: usize,
    state: std::ops::Range<usize>,
    pub frame: RenderFrame,
}

/// A copy of what the game asked to draw.
#[derive(Default)]
pub struct RenderFrame {
    pub header: FrameHeader,
    pub sprites: Vec<DrawCmd>,
    pub texts: Vec<TextCmd>,
}

/// Host import modules and the capability that unlocks each.
const CORE_MODULE: &str = "mehfil";
const MP_MODULE: &str = "mehfil_mp";

impl GameVm {
    pub fn load(ext: &Extension) -> Result<Self, String> {
        let wasm = ext.wasm()?;
        let multiplayer = ext.multiplayer().is_some();

        let engine = Engine::new(&Config::default());
        let module = Module::new(&engine, &wasm).map_err(|e| format!("invalid module: {e}"))?;

        // Refuse imports the manifest did not ask for, with a clear message.
        for import in module.imports() {
            let granted = match import.module() {
                CORE_MODULE => true,
                MP_MODULE => multiplayer,
                _ => false,
            };
            if !granted {
                return Err(format!(
                    "{} imports {}.{}, which its declared capabilities do not grant",
                    ext.id(),
                    import.module(),
                    import.name()
                ));
            }
        }

        let mut store = Store::new(
            &engine,
            HostData {
                game_id: ext.id().to_owned(),
                player_names: Vec::new(),
            },
        );
        let mut linker = <Linker<HostData>>::new(&engine);
        linker
            .func_wrap(
                CORE_MODULE,
                "log",
                |caller: Caller<'_, HostData>, ptr: u32, len: u32| {
                    if let Some(text) = read_str(&caller, ptr, len) {
                        println!("[{}] {text}", caller.data().game_id);
                    }
                },
            )
            .map_err(|e| e.to_string())?;
        if multiplayer {
            linker
                .func_wrap(
                    MP_MODULE,
                    "player_name",
                    |mut caller: Caller<'_, HostData>, handle: u32, ptr: u32, cap: u32| -> u32 {
                        let name = caller
                            .data()
                            .player_names
                            .get(handle as usize)
                            .cloned()
                            .unwrap_or_else(|| format!("Player {}", handle + 1));
                        let Some(mem) = caller.get_export("memory").and_then(|e| e.into_memory())
                        else {
                            return 0;
                        };
                        let bytes = truncate_utf8(&name, cap as usize).as_bytes();
                        match mem.write(&mut caller, ptr as usize, bytes) {
                            Ok(()) => bytes.len() as u32,
                            Err(_) => 0,
                        }
                    },
                )
                .map_err(|e| e.to_string())?;
        }

        let instance: Instance = linker
            .instantiate_and_start(&mut store, &module)
            .map_err(|e| format!("failed to start: {e}"))?;
        let memory = instance
            .get_memory(&store, "memory")
            .ok_or("module exports no memory")?;
        let abi = call_u32(&instance, &mut store, "mehfil_abi")?;
        if abi != mehfil_abi::ABI_VERSION {
            return Err(format!(
                "module built for ABI {abi}, platform has {}",
                mehfil_abi::ABI_VERSION
            ));
        }
        let config_ptr = call_u32(&instance, &mut store, "mehfil_config")? as usize;
        let inputs_ptr = call_u32(&instance, &mut store, "mehfil_inputs")? as usize;
        let state = instance
            .get_typed_func::<(), u64>(&store, "mehfil_state")
            .map_err(|e| format!("missing export mehfil_state: {e}"))?
            .call(&mut store, ())
            .map_err(|e| e.to_string())?;
        let state = (state >> 32) as usize..((state >> 32) + (state & 0xffff_ffff)) as usize;
        let mem_len = memory.data(&store).len();
        if state.end > mem_len || config_ptr + size_of::<InitConfig>() > mem_len {
            return Err("module reported regions outside its memory".into());
        }

        let typed = |name: &str| -> Result<TypedFunc<(), ()>, String> {
            instance
                .get_typed_func::<(), ()>(&store, name)
                .map_err(|e| format!("missing export {name}: {e}"))
        };
        Ok(Self {
            init: typed("mehfil_init")?,
            step: typed("mehfil_step")?,
            render: instance
                .get_typed_func::<u32, u32>(&store, "mehfil_render")
                .map_err(|e| format!("missing export mehfil_render: {e}"))?,
            result: instance
                .get_typed_func::<u32, u32>(&store, "mehfil_result")
                .ok(),
            skills: instance
                .get_typed_func::<u32, u32>(&store, "mehfil_skills")
                .ok(),
            store,
            memory,
            config_ptr,
            inputs_ptr,
            state,
            frame: RenderFrame::default(),
        })
    }

    pub fn set_player_names(&mut self, names: Vec<String>) {
        self.store.data_mut().player_names = names;
    }

    pub fn init(&mut self, cfg: &InitConfig) -> Result<(), String> {
        let ptr = self.config_ptr;
        self.memory
            .write(&mut self.store, ptr, bytemuck::bytes_of(cfg))
            .map_err(|e| e.to_string())?;
        self.init
            .call(&mut self.store, ())
            .map_err(|e| format!("init trapped: {e}"))
    }

    pub fn step(&mut self, inputs: &InputFrame) -> Result<(), String> {
        let ptr = self.inputs_ptr;
        self.memory
            .write(&mut self.store, ptr, bytemuck::bytes_of(inputs))
            .map_err(|e| e.to_string())?;
        self.step
            .call(&mut self.store, ())
            .map_err(|e| format!("step trapped: {e}"))
    }

    /// Size of one rollback snapshot in bytes.
    pub fn state_len(&self) -> usize {
        self.state.len()
    }

    pub fn save_into(&self, buf: &mut Vec<u8>) {
        buf.clear();
        buf.extend_from_slice(&self.memory.data(&self.store)[self.state.clone()]);
    }

    pub fn restore(&mut self, data: &[u8]) {
        let range = self.state.clone();
        self.memory.data_mut(&mut self.store)[range].copy_from_slice(data);
    }

    pub fn checksum(&self) -> u128 {
        fnv1a(&self.memory.data(&self.store)[self.state.clone()]) as u128
    }

    /// How the match stands for `local`, if the game reports results.
    pub fn result(&mut self, local: u32) -> Option<MatchResult> {
        let f = self.result.as_ref()?;
        let ptr = f.call(&mut self.store, local).ok()?;
        read_pod(self.memory.data(&self.store), ptr as usize)
    }

    /// `local`'s skills and cooldowns, if the game reports them.
    pub fn skills(&mut self, local: u32) -> Option<SkillBar> {
        let f = self.skills.as_ref()?;
        let ptr = f.call(&mut self.store, local).ok()?;
        let mut bar: SkillBar = read_pod(self.memory.data(&self.store), ptr as usize)?;
        bar.count = bar.count.min(mehfil_abi::MAX_SKILLS as u32);
        Some(bar)
    }

    /// Asks the game to draw from `local` player's point of view.
    pub fn render(&mut self, local: u32) -> Result<&RenderFrame, String> {
        let ptr = self
            .render
            .call(&mut self.store, local)
            .map_err(|e| format!("render trapped: {e}"))?;
        let mem = self.memory.data(&self.store);
        let header: FrameHeader = read_pod(mem, ptr as usize).ok_or("bad frame header")?;
        let f = &mut self.frame;
        f.header = header;
        f.sprites.clear();
        f.texts.clear();
        read_pod_slice(
            mem,
            header.sprites_ptr as usize,
            header.sprite_count as usize,
            &mut f.sprites,
        );
        read_pod_slice(
            mem,
            header.texts_ptr as usize,
            header.text_count as usize,
            &mut f.texts,
        );
        Ok(&self.frame)
    }
}

fn call_u32(instance: &Instance, store: &mut Store<HostData>, name: &str) -> Result<u32, String> {
    instance
        .get_typed_func::<(), u32>(&*store, name)
        .map_err(|e| format!("missing export {name}: {e}"))?
        .call(store, ())
        .map_err(|e| format!("{name} trapped: {e}"))
}

fn read_pod<T: bytemuck::Pod>(mem: &[u8], at: usize) -> Option<T> {
    let bytes = mem.get(at..at + size_of::<T>())?;
    Some(bytemuck::pod_read_unaligned(bytes))
}

fn read_pod_slice<T: bytemuck::Pod>(mem: &[u8], at: usize, count: usize, out: &mut Vec<T>) {
    let count = count.min(1 << 16);
    let Some(bytes) = mem.get(at..at + count * size_of::<T>()) else {
        return;
    };
    out.resize(count, T::zeroed());
    bytemuck::cast_slice_mut::<T, u8>(out).copy_from_slice(bytes);
}

fn read_str(caller: &Caller<'_, HostData>, ptr: u32, len: u32) -> Option<String> {
    let mem = caller.get_export("memory")?.into_memory()?;
    let data = mem.data(caller);
    let bytes = data.get(ptr as usize..(ptr as usize).checked_add(len.min(4096) as usize)?)?;
    Some(String::from_utf8_lossy(bytes).into_owned())
}

fn truncate_utf8(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for chunk in bytes.chunks_exact(8) {
        h ^= u64::from_le_bytes(chunk.try_into().unwrap());
        h = h.wrapping_mul(0x100000001b3);
    }
    for &b in bytes.chunks_exact(8).remainder() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;
    use bytemuck::Zeroable;
    use mehfil_abi::{Input, buttons};

    fn shooter() -> Option<Extension> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../dist/extensions/mehfil.shooter");
        Extension::load(&dir).ok()
    }

    /// Power-ups, lives, scores and the end of a Horde match, through
    /// rollback, and the result the platform records.
    #[test]
    fn horde_match_ends_and_reports() {
        let Some(ext) = shooter() else {
            eprintln!("skipped: run `cargo xtask dist` first");
            return;
        };
        let cfg = InitConfig {
            seed: 11,
            num_players: 2,
            mode: 0,
            teams: [0; 8],
            param: 100,
            _pad: 0,
        };
        let mut vm = GameVm::load(&ext).unwrap();
        vm.init(&cfg).unwrap();
        // Long enough for timed power-ups (every 12 s) and a few waves.
        for t in 0..1500 {
            vm.step(&inputs(t, 2)).unwrap();
        }
        let mut snap = Vec::new();
        vm.save_into(&mut snap);
        for t in 1500..1800 {
            vm.step(&inputs(t, 2)).unwrap();
        }
        let a = vm.checksum();
        vm.restore(&snap);
        for t in 1500..1800 {
            vm.step(&inputs(t, 2)).unwrap();
        }
        assert_eq!(a, vm.checksum(), "re-simulation diverged");
        let bar = vm.skills(0).expect("the shooter reports skills");
        assert_eq!(bar.count, 4);
        assert_eq!(bar.skills[1].name(), "Grenade");
        assert!(bar.skills.iter().all(|k| k.cooldown <= k.cooldown_max));
        let mid = vm.result(0).expect("the shooter reports results");
        assert_eq!(mid.over, 0);
        assert!(mid.score > 0, "kills should score: {mid:?}");

        // Now stand still and stop shooting: three lives each run out.
        let mut t = 1800;
        let idle = {
            let mut f = InputFrame::zeroed();
            f.connected = 0b11;
            f
        };
        while vm.result(0).unwrap().over == 0 {
            vm.step(&idle).unwrap();
            t += 1;
            assert!(t < 1800 + 60 * 60 * 10, "the match never ended");
        }
        let end = vm.result(0).unwrap();
        assert!(end.score >= mid.score && end.stat >= 1, "{end:?}");
        // Once over, the match holds still.
        vm.step(&idle).unwrap();
        assert_eq!(vm.result(0).unwrap().score, end.score);
        vm.render(0).unwrap();
        assert!(vm.frame.texts.iter().any(|x| x.as_str() == "Game over"));
    }

    /// Plays Horde with a simple kiting bot that sees only what is drawn,
    /// and prints how far it gets: a check on the game's balance.
    /// `cargo test --release -p mehfil balance_probe -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn balance_probe() {
        let Some(ext) = shooter() else { return };
        for (label, smart) in [("idle", false), ("kiting bot", true)] {
            for seed in [1, 2, 3] {
                let mut vm = GameVm::load(&ext).unwrap();
                vm.init(&InitConfig {
                    seed,
                    num_players: 1,
                    mode: 0,
                    teams: [0; 8],
                    param: 300,
                    _pad: 0,
                })
                .unwrap();
                let mut t = 0u32;
                let limit = 60 * 60 * 10;
                while t < limit && vm.result(0).unwrap().over == 0 {
                    let mut f = InputFrame::zeroed();
                    f.connected = 1;
                    if smart {
                        f.inputs[0] = kite(&mut vm, t);
                    }
                    vm.step(&f).unwrap();
                    t += 1;
                }
                let r = vm.result(0).unwrap();
                println!(
                    "{label:>10} seed {seed}: wave {:>2}  score {:>6}  lasted {:>4}s{}",
                    r.stat,
                    r.score,
                    t / 60,
                    if t >= limit { " (still alive)" } else { "" }
                );
            }
        }
    }

    /// A bot that sees the drawn frame: aims at the nearest enemy, backs
    /// away from crowds, and uses skills when they make sense.
    fn kite(vm: &mut GameVm, t: u32) -> Input {
        use mehfil_abi::{role, shape};
        let frame = vm.render(0).unwrap();
        let (cx, cy) = (frame.header.cam_x, frame.header.cam_y);
        let enemies: Vec<(f32, f32)> = frame
            .sprites
            .iter()
            .filter(|s| s.role == role::ENEMY && s.shape == shape::CIRCLE)
            .map(|s| (s.x - cx, s.y - cy))
            .collect();
        let hp: u32 = frame
            .texts
            .iter()
            .find_map(|x| {
                x.as_str()
                    .strip_prefix("HP ")?
                    .split(' ')
                    .next()?
                    .parse()
                    .ok()
            })
            .unwrap_or(100);
        let near = |r: f32| {
            enemies
                .iter()
                .filter(|(x, y)| x * x + y * y < r * r)
                .count()
        };
        let nearest = enemies
            .iter()
            .copied()
            .min_by(|a, b| (a.0 * a.0 + a.1 * a.1).total_cmp(&(b.0 * b.0 + b.1 * b.1)));
        // Away from everything close, weighted by closeness, plus a slow
        // circle so the bot does not pin itself in a corner.
        let (mut mx, mut my) = ((t as f32 * 0.01).cos() * 0.4, (t as f32 * 0.01).sin() * 0.4);
        for &(x, y) in &enemies {
            let d2 = (x * x + y * y).max(1.0);
            if d2 < 450.0 * 450.0 {
                mx -= x / d2 * 120.0;
                my -= y / d2 * 120.0;
            }
        }
        let mut held = 0;
        if let Some((x, y)) = nearest {
            let d = (x * x + y * y).sqrt();
            if d < 70.0 {
                held |= buttons::DASH;
            }
            if near(300.0) >= 5 {
                held |= buttons::SKILL_2;
            }
            if near(200.0) >= 6 {
                held |= buttons::SKILL_3;
            }
        }
        if hp < 45 {
            held |= buttons::SKILL_4;
        }
        let (ax, ay) = nearest.unwrap_or((300.0, 0.0));
        let l = (mx * mx + my * my).sqrt().max(1.0);
        Input {
            move_x: (mx / l * 127.0) as i8,
            move_y: (my / l * 127.0) as i8,
            buttons: buttons::FIRE | held,
            aim_x: ax.clamp(-30000.0, 30000.0) as i16,
            aim_y: ay.clamp(-30000.0, 30000.0) as i16,
        }
    }

    fn inputs(t: u32, n: usize) -> InputFrame {
        let mut f = InputFrame::zeroed();
        for i in 0..n {
            let k = (t as i32 * (i as i32 + 3)) % 255 - 127;
            f.inputs[i] = Input {
                move_x: k as i8,
                move_y: (-k / 2) as i8,
                buttons: if t % 3 == 0 { buttons::FIRE } else { 0 }
                    | if t % 97 == 0 { buttons::DASH } else { 0 }
                    | if t % 211 == 0 { buttons::SKILL_2 } else { 0 }
                    | if t % 401 == 0 { buttons::SKILL_3 } else { 0 }
                    | if t % 613 == 0 { buttons::SKILL_4 } else { 0 },
                aim_x: (k * 7) as i16,
                aim_y: 300,
            };
        }
        f.connected = (1 << n) - 1;
        f
    }

    /// Rolling back and re-simulating must give exactly the same state.
    #[test]
    fn rollback_is_deterministic() {
        let Some(ext) = shooter() else {
            eprintln!("skipped: run `cargo xtask dist` first");
            return;
        };
        for mode in [0, 1] {
            let mut vm = GameVm::load(&ext).unwrap();
            let cfg = InitConfig {
                seed: 7,
                num_players: 4,
                mode,
                teams: [0, 1, 0, 1, 0, 0, 0, 0],
                param: 1000,
                _pad: 0,
            };
            vm.init(&cfg).unwrap();
            for t in 0..300 {
                vm.step(&inputs(t, 4)).unwrap();
            }
            let mut snap = Vec::new();
            vm.save_into(&mut snap);
            for t in 300..400 {
                vm.step(&inputs(t, 4)).unwrap();
            }
            let a = vm.checksum();
            vm.restore(&snap);
            for t in 300..400 {
                vm.step(&inputs(t, 4)).unwrap();
            }
            assert_eq!(a, vm.checksum(), "mode {mode}: re-simulation diverged");

            // A fresh VM fed the same inputs ends in the same state too.
            let mut other = GameVm::load(&ext).unwrap();
            other.init(&cfg).unwrap();
            for t in 0..400 {
                other.step(&inputs(t, 4)).unwrap();
            }
            assert_eq!(a, other.checksum(), "mode {mode}: two runs diverged");
            vm.render(0).unwrap();
            assert!(!vm.frame.sprites.is_empty());
        }
    }

    /// Not a pass/fail test: prints step cost at swarm sizes.
    /// `cargo test --release -p mehfil -- --ignored --nocapture swarm`
    #[test]
    #[ignore]
    fn swarm_cost() {
        let ext = shooter().expect("run `cargo xtask dist` first");
        for n in [500u32, 1000, 2000, 4000] {
            let mut vm = GameVm::load(&ext).unwrap();
            let cfg = InitConfig {
                seed: 1,
                num_players: 4,
                mode: 2,
                teams: [0; 8],
                param: n,
                _pad: 0,
            };
            vm.init(&cfg).unwrap();
            for t in 0..600 {
                vm.step(&inputs(t, 4)).unwrap();
            }
            let t0 = web_time::Instant::now();
            let steps = 300;
            for t in 600..600 + steps {
                vm.step(&inputs(t, 4)).unwrap();
            }
            let per_step = t0.elapsed().as_secs_f64() * 1000.0 / steps as f64;
            let mut snap = Vec::new();
            let t1 = web_time::Instant::now();
            for _ in 0..100 {
                vm.save_into(&mut snap);
            }
            let save = t1.elapsed().as_secs_f64() * 1000.0 / 100.0;
            vm.render(0).unwrap();
            println!(
                "{n:5} zombies: step {per_step:.3} ms, snapshot {} KiB in {save:.3} ms, {} sprites drawn",
                vm.state_len() / 1024,
                vm.frame.sprites.len()
            );
        }
    }
}
