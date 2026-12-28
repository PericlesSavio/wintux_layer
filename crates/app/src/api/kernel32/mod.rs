//! `kernel32.dll`: files, memory, processes and threads.

mod atoms;
mod characters;
pub mod child;
mod console;
mod critical_sections;
pub mod drives;
mod exceptions;
pub(super) mod files;
pub(super) mod heaps;
mod libraries;
pub mod mapping;
mod memory;
mod messages;
mod old_files;
pub(super) mod process;
mod profiles;
mod resources;
mod search;
pub mod system;
mod temporary;
pub(super) mod threads;
pub mod time;
mod wide;

pub use atoms::global_add_atom;
pub use characters::{lowercase, uppercase};
pub use files::{locate_existing, make_folders, read_path};
pub use process::exit;
pub use resources::{find_resource, read_name, resource_data};
pub use system::give_name;

use super::Export;

pub fn exports() -> Vec<Export> {
    let mut all = characters::exports();
    all.extend(atoms::exports());
    all.extend(console::exports());
    all.extend(critical_sections::exports());
    all.extend(drives::exports());
    all.extend(resources::exports());
    all.extend(exceptions::exports());
    all.extend(files::exports());
    all.extend(heaps::exports());
    all.extend(libraries::exports());
    all.extend(mapping::exports());
    all.extend(old_files::exports());
    all.extend(memory::exports());
    all.extend(messages::exports());
    all.extend(process::exports());
    all.extend(profiles::exports());
    all.extend(search::exports());
    all.extend(system::exports());
    all.extend(temporary::exports());
    all.extend(threads::exports());
    all.extend(time::exports());
    all.extend(wide::exports());
    all
}
