use std::fs;
use std::path::PathBuf;
use std::sync::OnceLock;

use num_traits::ToPrimitive;
use win32wasmify::memory::Permissions;
use win32wasmify::model::Program;
use win32wasmify::pe::{Image, PeError};
use win32wasmify::runtime::X86;
use win32wasmify::startup::ThreadImage;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn model() -> &'static Program {
    static MODEL: OnceLock<Program> = OnceLock::new();
    MODEL.get_or_init(|| {
        Program::parse(&fs::read_to_string(root().join("build/model/x86.ir")).unwrap()).unwrap()
    })
}

fn image(width: u32) -> Image {
    Image::parse(fs::read(root().join(format!("build/fixtures/tls{width}.exe"))).unwrap()).unwrap()
}

fn invoke(cpu: &mut X86<'_>, width: u32, target: u64, args: &[u64]) -> u64 {
    let top = 0x20010000u64;
    let stop = 0x20100000u64;
    let bytes = if width == 64 { 8 } else { 4 };
    let stack = top
        - if width == 64 {
            40
        } else {
            (args.len() as u64 + 1) * 4
        };
    cpu.machine
        .memory
        .write(stack, &stop.to_le_bytes()[..bytes])
        .unwrap();
    for (index, argument) in args.iter().enumerate() {
        if width == 64 {
            cpu.configure(["rcx", "rdx", "r8"][index], (*argument).into())
                .unwrap();
        } else {
            cpu.machine
                .memory
                .write(stack + 4 + index as u64 * 4, &argument.to_le_bytes()[..4])
                .unwrap();
        }
    }
    cpu.configure("rip", target.into()).unwrap();
    cpu.configure("rsp", stack.into()).unwrap();
    cpu.run_until(stop, 20000)
        .unwrap_or_else(|failure| panic!("PE{width} call {target:#x}: {failure}"));
    assert_eq!(
        cpu.register("rsp")
            .unwrap()
            .bits()
            .unwrap()
            .value
            .to_u64()
            .unwrap(),
        top - if width == 64 { 32 } else { 0 }
    );
    cpu.register("rax")
        .unwrap()
        .bits()
        .unwrap()
        .value
        .to_u64()
        .unwrap()
}

fn callbacks(cpu: &mut X86<'_>, width: u32, directory: u64, base: u64, reason: u64) -> Vec<u64> {
    let size = if width == 64 { 8 } else { 4 };
    let mut pointer = |address| {
        let bytes = cpu.machine.memory.read(address, size).unwrap();
        bytes.iter().enumerate().fold(0u64, |value, (index, byte)| {
            value | (u64::from(*byte) << (8 * index))
        })
    };
    let array = pointer(directory + 3 * size as u64);
    let mut targets = Vec::new();
    for index in 0..16 {
        let bytes = cpu
            .machine
            .memory
            .read(array + index * size as u64, size)
            .unwrap();
        let target = bytes.iter().enumerate().fold(0u64, |value, (index, byte)| {
            value | (u64::from(*byte) << (8 * index))
        });
        if target == 0 {
            return targets;
        }
        invoke(cpu, width, target, &[base, reason, 0]);
        targets.push(target);
    }
    panic!("TLS callback list did not terminate");
}

#[test]
fn tls_templates_callbacks_and_thread_segments_execute_through_the_sail_model() {
    for width in [32, 64] {
        let file = image(width);
        for base in [
            file.preferred_base - 0x100000,
            file.preferred_base + 0x200000,
        ] {
            let mut loaded = file.load(base).unwrap();
            let tls = loaded.tls.clone().unwrap();
            assert_eq!(
                &tls.template[..8],
                [0x7e, 0xa5, 0x5a, 0xc3, 0x91, 0x28, 0x42, 0x16]
            );
            assert_eq!(&tls.template[8..], [0; 19]);
            assert_eq!(tls.zero_fill, 0);
            assert_eq!(tls.callbacks.len(), 2);
            let thread_base = if width == 64 { 0x120000000 } else { 0x30000000 };
            let thread =
                ThreadImage::prepare(&mut loaded, thread_base, 0x20000000, 0x10000).unwrap();
            let index = (tls.index_address - loaded.base) as usize;
            assert_eq!(&loaded.bytes[index..index + 4], &[0; 4]);
            assert_eq!(&thread.bytes[0x4008..0x401b], &[0; 19]);
            let mut cpu = if width == 64 {
                X86::user64(model())
            } else {
                X86::user32(model())
            }
            .unwrap();
            loaded.install(&mut cpu.machine.memory).unwrap();
            cpu.machine
                .memory
                .map(thread_base, thread.bytes, Permissions::READ_WRITE)
                .unwrap();
            cpu.machine
                .memory
                .map(0x20000000, vec![0; 0x10000], Permissions::READ_WRITE)
                .unwrap();
            cpu.thread_base(width == 64, thread_base).unwrap();
            let attach = callbacks(&mut cpu, width, tls.directory_address, base, 1);
            assert_eq!(attach.len(), 2);
            assert_ne!(attach[1], tls.callbacks[1]);
            assert_eq!(invoke(&mut cpu, width, loaded.entry, &[]), 13);
            assert_eq!(
                callbacks(&mut cpu, width, tls.directory_address, base, 0),
                attach
            );
            assert_eq!(
                cpu.machine.memory.read(thread_base + 0x4008, 1).unwrap(),
                [0x9b]
            );
        }
    }
}

#[test]
fn thread_memory_checks_pointer_width_alignment_and_resource_boundaries() {
    for width in [32, 64] {
        let file = image(width);
        let mut loaded = file.load(file.preferred_base).unwrap();
        loaded.tls.as_mut().unwrap().characteristics = 15 << 20;
        assert!(matches!(
            ThreadImage::prepare(&mut loaded, 0x30000000, 0x20000000, 0x10000),
            Err(PeError::Malformed(_))
        ));
        loaded.tls.as_mut().unwrap().characteristics = 14 << 20;
        let valid = ThreadImage::prepare(&mut loaded, 0x30000000, 0x20000000, 0x10000).unwrap();
        assert_eq!((valid.thread.base + 0x4000) % 8192, 0);
        let unaligned = ThreadImage::prepare(&mut loaded, 0x30000103, 0x20000000, 0x10000).unwrap();
        let width_bytes = file.architecture.pointer_size();
        let pointer = unaligned.bytes[0x3000..0x3000 + width_bytes]
            .iter()
            .enumerate()
            .fold(0u64, |value, (index, byte)| {
                value | (u64::from(*byte) << (index * 8))
            });
        assert_eq!(pointer % 8192, 0);
        assert_eq!(pointer, 0x30006000);
        assert_eq!(
            &unaligned.bytes[(pointer - unaligned.thread.base) as usize..][..8],
            &loaded.tls.as_ref().unwrap().template[..8]
        );
        loaded.tls.as_mut().unwrap().template.truncate(8);
        loaded.tls.as_mut().unwrap().zero_fill = 19;
        let extended = ThreadImage::prepare(&mut loaded, 0x30000000, 0x20000000, 0x10000).unwrap();
        assert_eq!(extended.bytes.len(), 0x4000 + 8 + 19);
        assert_eq!(&extended.bytes[0x4008..], [0; 19]);
        loaded.tls.as_mut().unwrap().zero_fill = u32::MAX;
        assert!(matches!(
            ThreadImage::prepare(&mut loaded, 0x30000000, 0x20000000, 0x10000),
            Err(PeError::Limit(_))
        ));
    }
    let file = image(32);
    let mut loaded = file.load(file.preferred_base).unwrap();
    loaded.tls.as_mut().unwrap().template.resize(0xc000, 0);
    let length = 0x10000;
    assert!(ThreadImage::prepare(&mut loaded, (1u64 << 32) - length, 0x20000000, 0x10000).is_ok());
    assert!(matches!(
        ThreadImage::prepare(&mut loaded, (1u64 << 32) - length + 1, 0x20000000, 0x10000),
        Err(PeError::Unsupported(_))
    ));
    let file = image(64);
    let mut loaded = file.load(file.preferred_base).unwrap();
    assert!(matches!(
        ThreadImage::prepare(&mut loaded, u64::MAX - 0x100, 0x20000000, 0x10000),
        Err(PeError::Malformed(_))
    ));
}

#[test]
fn unestablished_windows_zero_fill_behavior_reports_a_capability_error() {
    for width in [32, 64] {
        let mut bytes = fs::read(root().join(format!("build/fixtures/tls{width}.exe"))).unwrap();
        let file = Image::parse(bytes.clone()).unwrap();
        let rva = file.directory(9).rva;
        let section = file
            .sections
            .iter()
            .find(|section| section.rva <= rva && rva < section.rva + section.file_size)
            .unwrap();
        let offset = (section.file_offset + rva - section.rva) as usize
            + 4 * file.architecture.pointer_size();
        bytes[offset..offset + 4].copy_from_slice(&19u32.to_le_bytes());
        let file = Image::parse(bytes).unwrap();
        let directory = root()
            .join("build/integration")
            .join(format!("unsupported-tls-{width}-{}", std::process::id()));
        for profile in [
            win32wasmify::backend::Profile::Standard32,
            win32wasmify::backend::Profile::WaniNative64,
        ] {
            let base = if width == 32 && profile == win32wasmify::backend::Profile::WaniNative64 {
                0x40000000
            } else {
                file.preferred_base
            };
            let error = win32wasmify::backend::emit_pe(model(), &file, base, &directory, profile)
                .unwrap_err();
            assert!(
                error.to_string().contains("nonzero TLS SizeOfZeroFill"),
                "{error}"
            );
            assert!(!directory.exists());
        }
    }
}
