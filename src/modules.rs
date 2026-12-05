//! Image registry and import binding, including forwarded exports.

use std::collections::{BTreeMap, BTreeSet};

use crate::pe::{Architecture, ExportTarget, ImportSymbol, LoadedImage, PeError};

#[derive(Default)]
pub struct Modules {
    pub images: BTreeMap<String, LoadedImage>,
}

fn library_name(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".dll") || lower.ends_with(".exe") {
        lower
    } else {
        lower + ".dll"
    }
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
        self.images.insert(name, image);
        Ok(())
    }

    pub fn resolve(&self, library: &str, symbol: &ImportSymbol) -> Result<u64, PeError> {
        self.resolve_chain(library, symbol, &mut BTreeSet::new())
    }

    fn resolve_chain(
        &self,
        library: &str,
        symbol: &ImportSymbol,
        seen: &mut BTreeSet<(String, ImportSymbol)>,
    ) -> Result<u64, PeError> {
        let library = library_name(library);
        if !seen.insert((library.clone(), symbol.clone())) {
            return Err(PeError::Malformed(format!(
                "export forwarding cycle at {library}!{symbol:?}"
            )));
        }
        let export = self
            .images
            .get(&library)
            .and_then(|image| image.export(symbol))
            .ok_or_else(|| PeError::UnresolvedImport {
                library: library.clone(),
                symbol: symbol.clone(),
            })?;
        match &export.target {
            ExportTarget::Address(address) => Ok(*address),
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
                self.resolve_chain(library, &symbol, seen)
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
