//! Media requests — non-admin wishlist rows with a provider snapshot or a
//! manual title/description fallback.

mod model;
mod repo;

pub use model::*;
pub use repo::*;

#[cfg(test)]
mod tests;
