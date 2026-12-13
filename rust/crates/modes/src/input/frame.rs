//! Publication requests made by the single synchronous frame driver.

use uqm_engine::graphics::present::PresentationSource;
use uqm_engine::graphics::renderer::Renderer;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresentationBoundary {
    LoopEntry,
    CallbackComplete,
}

/// U03 chooses when to publish. The renderer owns the publication itself.
pub fn notify_present(renderer: &Renderer, boundary: PresentationBoundary) {
    renderer.commit_from(match boundary {
        PresentationBoundary::LoopEntry => PresentationSource::InputLoopEntry,
        PresentationBoundary::CallbackComplete => PresentationSource::InputLoopComplete,
    });
}
