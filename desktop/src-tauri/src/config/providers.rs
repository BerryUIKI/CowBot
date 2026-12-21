//! Provider construction helpers for the desktop configuration (ADR-0012,
//! ADR-0016, ADR-0021, ADR-0048).

use super::*;

#[allow(clippy::too_many_arguments)]
pub fn assemble_provider(
    id: String,
    name: &str,
    protocol: ProviderProtocol,
    base_url: &str,
    models: &[String],
    model: &str,
    api_key: Option<&str>,
    model_metadata: BTreeMap<String, ModelMetadata>,
    source: ProviderSource,
) -> Result<ProviderConfig, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Provider name is required.".to_string());
    }
    let (base_url, model) = validate_endpoint(base_url, model)?;
    Ok(ProviderConfig {
        id,
        name: name.to_string(),
        protocol,
        base_url,
        source,
        models: normalized_models(models, &model),
        model,
        model_metadata: normalized_metadata(model_metadata),
        api_key: normalize_api_key(api_key),
    })
}

/// Keep the metadata that says something.
///
/// A model without a known window is a supported state, and its price is still
/// a fact worth keeping: the official API's model list reports prices from the
/// start and windows later (ADR-0079), so dropping a windowless entry would
/// quietly price every official turn at nothing.
pub fn normalized_metadata(
    metadata: BTreeMap<String, ModelMetadata>,
) -> BTreeMap<String, ModelMetadata> {
    metadata
        .into_iter()
        .filter(|(_, metadata)| {
            metadata.context_window.is_some()
                || metadata.max_output_tokens.is_some()
                || metadata.input_per_million.is_some()
                || metadata.output_per_million.is_some()
                || metadata.cache_read_per_million.is_some()
                || metadata.cache_write_per_million.is_some()
        })
        .collect()
}
