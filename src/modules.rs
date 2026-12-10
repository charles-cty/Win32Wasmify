//! Image registry and import binding, including forwarded exports.

use std::collections::{BTreeMap, BTreeSet};

use crate::pe::{Architecture, ExportTarget, ImportSymbol, LoadedImage, PeError};

#[derive(Default)]
pub struct Modules {
    pub images: BTreeMap<String, LoadedImage>,
}

pub fn library_name(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".dll") || lower.ends_with(".exe") {
        lower
    } else {
        lower + ".dll"
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Target {
    Address(u64),
    Api(crate::api::Api),
}

pub struct Resolution {
    pub target: Target,
    pub modules: Vec<String>,
}

impl Modules {
    pub fn insert(&mut self, name: &str, image: LoadedImage) -> Result<(), PeError> {
        let name = library_name(name);
        if self.images.contains_key(&name) {
            return Err(PeError::Malformed(format!(
                "duplicate loaded module {name}"
            )));
        }
        if self
            .images
            .values()
            .any(|loaded| loaded.architecture != image.architecture)
        {
            return Err(PeError::Unsupported(
                "mixed guest ISA widths in one module registry".into(),
            ));
        }
        let end = image
            .base
            .checked_add(image.bytes.len() as u64)
            .ok_or_else(|| PeError::Malformed("module extent overflow".into()))?;
        if self
            .images
            .values()
            .any(|loaded| image.base < loaded.base + loaded.bytes.len() as u64 && loaded.base < end)
        {
            return Err(PeError::Malformed(format!(
                "overlapping loaded module {name}"
            )));
        }
        self.images.insert(name, image);
        Ok(())
    }

    pub fn resolve(&self, library: &str, symbol: &ImportSymbol) -> Result<u64, PeError> {
        match self.resolve_import(library, symbol, false)?.target {
            Target::Address(address) => Ok(address),
            Target::Api(_) => Err(PeError::UnresolvedImport {
                library: library_name(library),
                symbol: symbol.clone(),
            }),
        }
    }

    pub fn resolve_import(
        &self,
        library: &str,
        symbol: &ImportSymbol,
        sdk: bool,
    ) -> Result<Resolution, PeError> {
        let mut modules = Vec::new();
        let target =
            self.resolve_chain(library, symbol, sdk, &mut BTreeSet::new(), &mut modules)?;
        Ok(Resolution { target, modules })
    }

    fn resolve_chain(
        &self,
        library: &str,
        symbol: &ImportSymbol,
        sdk: bool,
        seen: &mut BTreeSet<(String, ImportSymbol)>,
        modules: &mut Vec<String>,
    ) -> Result<Target, PeError> {
        if seen.len() >= 256 {
            return Err(PeError::Limit("export forwarding exceeds 256 steps".into()));
        }
        let library = library_name(library);
        let library = if self.images.contains_key(&library) {
            library
        } else {
            crate::api::host_library(&library)
        };
        if !seen.insert((library.clone(), symbol.clone())) {
            return Err(PeError::Malformed(format!(
                "export forwarding cycle at {library}!{symbol:?}"
            )));
        }
        if !self.images.contains_key(&library) {
            let architecture = self
                .images
                .values()
                .next()
                .expect("module registry is nonempty")
                .architecture;
            if let Some(api) = crate::api::Api::find(architecture, &library, symbol) {
                if sdk || api.portable() {
                    return Ok(Target::Api(api));
                }
            }
        }
        let image = self.images.get(&library);
        if image.is_some() {
            modules.push(library.clone());
        }
        let export = image
            .and_then(|image| image.export(symbol))
            .ok_or_else(|| {
                if image.is_none() {
                    crate::api::missing(&library, symbol)
                } else {
                    PeError::UnresolvedImport {
                        library: library.clone(),
                        symbol: symbol.clone(),
                    }
                }
            })?;
        match &export.target {
            ExportTarget::Address(address) => Ok(Target::Address(*address)),
            ExportTarget::Forwarder(target) => {
                let (library, name) = target.rsplit_once('.').ok_or_else(|| {
                    PeError::Malformed(format!("invalid export forwarder {target}"))
                })?;
                let symbol = if let Some(ordinal) = name.strip_prefix('#') {
                    ImportSymbol::Ordinal(ordinal.parse().map_err(|_| {
                        PeError::Malformed(format!("invalid forwarded ordinal {target}"))
                    })?)
                } else {
                    ImportSymbol::Name(name.into())
                };
                self.resolve_chain(library, &symbol, sdk, seen, modules)
            }
        }
    }

    pub fn bind_all(&mut self) -> Result<(), PeError> {
        let mut bindings = Vec::new();
        for (name, image) in &self.images {
            for import in &image.imports {
                let address = self.resolve(&import.library, &import.symbol)?;
                if image.architecture == Architecture::X86 && address > u64::from(u32::MAX) {
                    return Err(PeError::Malformed(
                        "PE32 import address exceeds 32 bits".into(),
                    ));
                }
                bindings.push((name.clone(), import.iat_rva as usize, address));
            }
        }
        // Resolve the complete set before changing any IAT.
        for (name, offset, address) in bindings {
            let image = self.images.get_mut(&name).unwrap();
            let width = image.architecture.pointer_size();
            image.bytes[offset..offset + width].copy_from_slice(&address.to_le_bytes()[..width]);
        }
        Ok(())
    }
}
