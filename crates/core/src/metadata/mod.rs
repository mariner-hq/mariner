//! Metadata provider interface and shared types.
//!
//! Per ADR-005, every metadata source implements one common
//! [`MetadataProvider`] trait. This module defines that trait, along with the
//! shared result types ([`ProviderSearchResult`], [`ProviderMetadata`]) and
//! error type ([`ProviderError`]) that all providers share.
//!
//! Only a stub implementation ([`StubProvider`]) exists so far — real providers
//! are added in subsequent tasks.

mod provider;
mod stub;

pub use provider::{
    MetadataProvider, ParseProviderMediaTypeError, ProviderError, ProviderMediaType,
    ProviderMetadata, ProviderSearchResult,
};
pub use stub::StubProvider;
