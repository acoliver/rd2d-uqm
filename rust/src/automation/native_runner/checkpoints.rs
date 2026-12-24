use super::*;

/// How strictly a publication's own trace-prefix commitment is enforced.
///
/// The committed-prefix publication (v2 legacy or v3 token-bearing) is the
/// only shape the future Linux consumer may accept; the macOS session still
/// tolerates a v1 publication that carries no trace commitment.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CheckpointPolicy {
    PermissivePrefix,
    CommittedPrefixOnly,
}

/// Verify the committed trace prefix a publication claims against the journal
/// bytes observed now, and report the checkpoint obligations it newly commits.
///
/// Shared by the macOS observation path and the future Linux consumer. The
/// cursor and the semantic claim travel with the session so a caller that
/// polls the same journal keeps its incremental parse.
pub(super) fn verify_checkpoint_prefix(
    cursor: &mut crate::automation::native_trace_cursor::TraceCursor,
    trace_path: &Path,
    trace_limit: u64,
    plan: Option<&crate::automation::native_checkpoint::NativeCheckpointPlan>,
    state: &NativeWindowChildState,
    handled_checkpoints: usize,
    policy: CheckpointPolicy,
) -> io::Result<Vec<usize>> {
    Ok(verified_checkpoints(
        cursor,
        trace_path,
        trace_limit,
        plan,
        state,
        handled_checkpoints,
        policy,
    )?
    .into_iter()
    .map(|checkpoint| checkpoint.action_index)
    .collect())
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct VerifiedCheckpoint {
    pub(super) action_index: usize,
    pub(super) reference: Option<crate::automation::native_checkpoint::CaptureReference>,
}

pub(super) fn verified_checkpoints(
    cursor: &mut crate::automation::native_trace_cursor::TraceCursor,
    trace_path: &Path,
    trace_limit: u64,
    plan: Option<&crate::automation::native_checkpoint::NativeCheckpointPlan>,
    state: &NativeWindowChildState,
    handled_checkpoints: usize,
    policy: CheckpointPolicy,
) -> io::Result<Vec<VerifiedCheckpoint>> {
    verify_checkpoints_from(cursor, plan, state, handled_checkpoints, policy, || {
        read_regular_file_nofollow_bounded(trace_path, trace_limit).map_err(io::Error::other)
    })
}

/// The part of the trace the publication commits to, and its record count.
fn committed_prefix<'a>(
    state: &'a NativeWindowChildState,
    bytes: &'a [u8],
    strict: bool,
) -> io::Result<(&'a [u8], usize)> {
    // The candidate still owns the writable journal. Revalidate its current bytes.
    let prefix = match &state.trace_prefix {
        Some(claim) => claim
            .verify(bytes)
            .ok_or_else(|| io::Error::other("native trace prefix commitment mismatch"))?,
        None => bytes,
    };
    let count = usize::try_from(state.semantic.trace_record_count).map_err(io::Error::other)?;
    let records = || {
        prefix
            .split(|&byte| byte == b'\n')
            .filter(|line| !line.is_empty())
            .count()
    };
    if strict && records() != count {
        return Err(io::Error::other(
            "native committed prefix record count differs from publication",
        ));
    }
    Ok((prefix, count))
}

pub(super) fn verify_checkpoints_from<B: AsRef<[u8]>>(
    cursor: &mut crate::automation::native_trace_cursor::TraceCursor,
    plan: Option<&crate::automation::native_checkpoint::NativeCheckpointPlan>,
    state: &NativeWindowChildState,
    handled_checkpoints: usize,
    policy: CheckpointPolicy,
    read: impl FnOnce() -> io::Result<B>,
) -> io::Result<Vec<VerifiedCheckpoint>> {
    let strict = policy == CheckpointPolicy::CommittedPrefixOnly;
    if strict
        && (state.schema != crate::automation::native_window::COMMITTED_NATIVE_WINDOW_STATE_SCHEMA
            || state.trace_prefix.is_none())
    {
        return Err(io::Error::other(
            "native publication has no committed trace prefix",
        ));
    }
    let Some(plan) = plan else {
        return if strict {
            Err(io::Error::other(
                "native publication requires a checkpoint plan",
            ))
        } else {
            Ok(Vec::new())
        };
    };
    if state.semantic.trace_record_count == 0 {
        return if strict {
            Err(io::Error::other("native publication has no trace records"))
        } else {
            Ok(Vec::new())
        };
    }
    let observed = read()?;
    let bytes = observed.as_ref();
    let (prefix, count) = committed_prefix(state, bytes, strict)?;
    let claim = PrefixClaim {
        count,
        plan,
        semantic: &state.semantic,
        handled_checkpoints,
    };
    let verified = if strict {
        cursor.verify_prefix_with_references(prefix, &claim, true)
    } else {
        cursor.verify_prefix(prefix, &claim)
    }
    .map_err(prefix_error)?;
    if verified.committed < handled_checkpoints {
        return Err(io::Error::other("native committed checkpoints regressed"));
    }
    if verified
        .new_marker_frames
        .iter()
        .any(|frame| *frame != Some(state.committed_presentation))
    {
        return Err(io::Error::other(
            "native checkpoint missed its committed presentation",
        ));
    }
    let mut references = verified.capture_references.into_iter();
    Ok(plan.checkpoints[handled_checkpoints..verified.committed]
        .iter()
        .map(|item| VerifiedCheckpoint {
            action_index: item.action_index,
            reference: references.next().flatten(),
        })
        .collect())
}

/// Present a rejected publication prefix with the failure the controller reports.
pub(super) fn prefix_error(error: PrefixError) -> io::Error {
    match error {
        PrefixError::Trace(error) => io::Error::other(error),
        PrefixError::Short | PrefixError::SemanticMismatch => {
            io::Error::other("native checkpoint trace cursor differs from publication")
        }
        PrefixError::Semantic(error) => io::Error::other(error),
        PrefixError::Checkpoint(message) => io::Error::other(message),
    }
}
