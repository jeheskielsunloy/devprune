pub mod docker;
pub mod go;
pub mod node;
pub mod python;
pub mod rust_lang;

use rayon::prelude::*;

use crate::config::Config;
use crate::provider::{DiscoveryReport, Provider, ProviderId};

pub fn all_providers() -> Vec<Box<dyn Provider>> {
    vec![
        Box::new(docker::DockerProvider),
        Box::new(node::NodeProvider),
        Box::new(rust_lang::RustProvider),
        Box::new(python::PythonProvider),
        Box::new(go::GoProvider),
    ]
}

pub fn discover_all(config: &Config, filter: Option<&[ProviderId]>) -> DiscoveryReport {
    let providers: Vec<Box<dyn Provider>> = all_providers()
        .into_iter()
        .filter(|p| config.is_provider_enabled(p.id()))
        .filter(|p| filter.map_or(true, |f| f.contains(&p.id())))
        .collect();

    let reports: Vec<DiscoveryReport> = providers
        .par_iter()
        .map(|p| p.discover(config))
        .collect();

    let mut combined = DiscoveryReport::default();
    for r in reports {
        combined.artifacts.extend(r.artifacts);
        combined.errors.extend(r.errors);
    }
    combined
        .artifacts
        .sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes));
    combined
}
