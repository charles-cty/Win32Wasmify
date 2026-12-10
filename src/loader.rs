//! Supplied PE dependency graph, placement and initialization order.
use std::collections::{BTreeMap, BTreeSet};

use crate::modules::{Modules, library_name};
use crate::pe::{Architecture, Image, LoadedImage, PeError};

pub struct Library {
    pub name: String,
    pub image: Image,
    pub base: Option<u64>,
}

pub struct Inputs<'a> {
    pub executable_name: &'a str,
    pub libraries: &'a [Library],
    pub resources: &'a [Resource],
}

pub struct Resource {
    pub name: String,
    pub bytes: Vec<u8>,
}

pub struct Process {
    pub modules: Modules,
    pub order: Vec<String>,
    pub entries: BTreeMap<String, Option<u64>>,
}

pub const MAIN: &str = "__main__.exe";

impl Process {
    pub fn load(
        main: &Image,
        base: u64,
        libraries: &[Library],
        native64: bool,
    ) -> Result<Self, PeError> {
        if libraries.len() > 256 {
            return Err(PeError::Limit("more than 256 supplied DLLs".into()));
        }
        if main.is_dll {
            return Err(PeError::Unsupported("DLL process entry".into()));
        }
        validate(main)?;
        // WANI reserves its maximum Wasm allocation plus the low guard page.
        const NATIVE_LOW_END: u64 = 0x10010000;
        if native64 && base < NATIVE_LOW_END {
            return Err(PeError::Unsupported(
                "native image overlaps WANI's low allocation range".into(),
            ));
        }
        let mut modules = Modules::default();
        let mut entries = BTreeMap::from([(MAIN.into(), Some(base + u64::from(main.entry_rva)))]);
        modules.insert(MAIN, main.load(base)?)?;
        let mut available = BTreeMap::new();
        for library in libraries {
            let name = library_name(&library.name);
            if name == MAIN || available.insert(name.clone(), library).is_some() {
                return Err(PeError::Malformed(format!(
                    "duplicate supplied library {name}"
                )));
            }
        }
        let mut pending: Vec<_> = modules.images[MAIN]
            .imports
            .iter()
            .map(|import| (library_name(&import.library), import.symbol.clone()))
            .collect();
        let mut examined = BTreeSet::new();
        while let Some((name, symbol)) = pending.pop() {
            let name = if available.contains_key(&name) || modules.images.contains_key(&name) {
                name
            } else {
                crate::api::host_library(&name)
            };
            if !examined.insert((name.clone(), symbol.clone())) {
                continue;
            }
            if !modules.images.contains_key(&name) {
                let Some(library) = available.get(&name) else {
                    continue;
                };
                if !library.image.is_dll {
                    return Err(PeError::Malformed(format!(
                        "dependency {name} is not a DLL"
                    )));
                }
                if library.image.architecture != main.architecture {
                    return Err(PeError::Unsupported(
                        "mixed guest ISA widths in dependencies".into(),
                    ));
                }
                validate(&library.image)?;
                let total_bytes: u64 = modules
                    .images
                    .values()
                    .map(|image| image.bytes.len() as u64)
                    .sum();
                if total_bytes + u64::from(library.image.image_size) > 512 * 1024 * 1024 {
                    return Err(PeError::Limit("loaded images exceed 512 MiB".into()));
                }
                if native64 && library.base.is_some_and(|base| base < NATIVE_LOW_END) {
                    return Err(PeError::Unsupported(
                        "native DLL overlaps WANI's low allocation range".into(),
                    ));
                }
                let preferred = library.base.unwrap_or({
                    if native64 && library.image.preferred_base < NATIVE_LOW_END {
                        0x40000000
                    } else {
                        library.image.preferred_base
                    }
                });
                let extent =
                    |address: u64| address.checked_add(u64::from(library.image.image_size));
                let conflict = extent(preferred).is_none_or(|end| {
                    modules.images.values().any(|image| {
                        preferred < image.base + image.bytes.len() as u64 && image.base < end
                    })
                });
                let address = if conflict && library.base.is_none() {
                    let end = modules
                        .images
                        .values()
                        .map(|image| image.base + image.bytes.len() as u64)
                        .max()
                        .unwrap();
                    end.checked_add(0xffff)
                        .ok_or_else(|| PeError::Malformed("DLL placement overflow".into()))?
                        & !0xffff
                } else {
                    preferred
                };
                if main.architecture == Architecture::X86
                    && extent(address).is_none_or(|end| end > 1u64 << 32)
                {
                    return Err(PeError::Unsupported(
                        "PE32 DLL placement above 4 GiB".into(),
                    ));
                }
                let image = library.image.load(address)?;
                entries.insert(
                    name.clone(),
                    (library.image.entry_rva != 0).then_some(image.entry),
                );
                modules.insert(&name, image)?;
                pending.extend(
                    modules.images[&name]
                        .imports
                        .iter()
                        .map(|import| (library_name(&import.library), import.symbol.clone())),
                );
            }
            if let Some(crate::pe::Export {
                target: crate::pe::ExportTarget::Forwarder(target),
                ..
            }) = modules.images[&name].export(&symbol)
            {
                let (library, name) = target.rsplit_once('.').ok_or_else(|| {
                    PeError::Malformed(format!("invalid export forwarder {target}"))
                })?;
                let symbol = if let Some(ordinal) = name.strip_prefix('#') {
                    crate::pe::ImportSymbol::Ordinal(ordinal.parse().map_err(|_| {
                        PeError::Malformed(format!("invalid forwarded ordinal {target}"))
                    })?)
                } else {
                    crate::pe::ImportSymbol::Name(name.into())
                };
                pending.push((library_name(library), symbol));
            }
        }
        let mut edges = BTreeMap::<String, Vec<String>>::new();
        for name in modules.images.keys() {
            edges.insert(name.clone(), Vec::new());
        }
        for (name, image) in &modules.images {
            for import in &image.imports {
                let chain = modules
                    .resolve_import(&import.library, &import.symbol, native64)?
                    .modules;
                let mut parent = name;
                for dependency in &chain {
                    let dependencies = edges.get_mut(parent).unwrap();
                    if !dependencies.contains(dependency) {
                        dependencies.push(dependency.clone());
                    }
                    parent = dependency;
                }
            }
        }
        fn visit(
            name: &str,
            edges: &BTreeMap<String, Vec<String>>,
            seen: &mut BTreeSet<String>,
            order: &mut Vec<String>,
        ) {
            if !seen.insert(name.into()) {
                return;
            }
            for dependency in &edges[name] {
                visit(dependency, edges, seen, order);
            }
            if name != MAIN {
                order.push(name.into());
            }
        }
        let mut order = Vec::new();
        visit(MAIN, &edges, &mut BTreeSet::new(), &mut order);
        Ok(Self {
            modules,
            order,
            entries,
        })
    }

    pub fn into_images(self) -> (Vec<LoadedImage>, Vec<Option<u64>>) {
        let mut modules = self.modules.images;
        let mut names = vec![MAIN.to_owned()];
        names.extend(self.order);
        let entries = names.iter().map(|name| self.entries[name]).collect();
        let images = names
            .iter()
            .map(|name| modules.remove(name).unwrap())
            .collect();
        (images, entries)
    }
}

fn validate(image: &Image) -> Result<(), PeError> {
    if image.directory(14).size != 0 {
        return Err(PeError::Unsupported("CLR startup".into()));
    }
    Ok(())
}
