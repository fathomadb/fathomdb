use rusqlite::Connection;

use super::EvidenceErrorV1;
use crate::errors::EngineError;
use crate::frozen_read::{self, FrozenReadBinding, FrozenReadContextV1, ReadSurface};
use crate::scope::ScopePredicate;

pub(crate) fn authenticate_surface(
    connection: &Connection,
    context: &FrozenReadContextV1,
    scope: &ScopePredicate,
    surface: ReadSurface<'_>,
) -> Result<FrozenReadBinding, EngineError> {
    let binding = frozen_read::authenticate(connection, context, scope)
        .map_err(|_| EngineError::Evidence(EvidenceErrorV1::unavailable()))?;
    checkpoint(connection, context, &binding, scope, surface)?;
    Ok(binding)
}

pub(crate) fn checkpoint(
    connection: &Connection,
    context: &FrozenReadContextV1,
    binding: &FrozenReadBinding,
    scope: &ScopePredicate,
    surface: ReadSurface<'_>,
) -> Result<(), EngineError> {
    frozen_read::validate_snapshot(connection, &context.context, binding, scope, surface)
        .map(|_| ())
        .map_err(|_| EngineError::Evidence(EvidenceErrorV1::unavailable()))
}
