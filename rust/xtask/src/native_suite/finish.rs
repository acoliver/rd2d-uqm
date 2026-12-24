use super::*;

impl SuiteAccounting {
    pub(super) fn finish_with(
        &mut self,
        mut published: impl FnMut(&str) -> Result<(), String>,
    ) -> Result<(), String> {
        self.publish_final_event(&mut published)?;
        self.publish_reports(&mut published)?;
        let index = SuiteIndex {
            schema: "uqm-native-suite-index-v1".into(),
            passed: self.manifest.passed,
            files: inventory(&self.root)?,
        };
        published("before:suite-index.json")?;
        self.publish(
            "suite-index.json",
            &serde_json::to_vec_pretty(&index).map_err(|error| error.to_string())?,
        )
        .map_err(|error| error.to_string())?;
        Ok(())
    }

    fn publish_final_event(
        &mut self,
        published: &mut impl FnMut(&str) -> Result<(), String>,
    ) -> Result<(), String> {
        if self.manifest.finalized
            || self
                .manifest
                .scenarios
                .iter()
                .any(|row| matches!(row.state, ScenarioState::Attempted))
        {
            return Err("native suite cannot finalize an active attempt or finalized run".into());
        }
        self.manifest.passed = self
            .manifest
            .scenarios
            .iter()
            .all(|row| matches!(row.state, ScenarioState::Completed { .. }))
            && self.manifest.first_failure.is_none();
        if !self.manifest.passed && self.manifest.first_failure.is_none() {
            return Err("native suite cannot silently omit selected scenarios".into());
        }
        let prior = crate::evidence::read_regular_relative(&self.root, "suite-status.json")
            .map_err(|error| error.to_string())?;
        self.publish("suite-finalization-intent.json", &prior)
            .map_err(|error| error.to_string())?;
        published("suite-finalization-intent.json")?;
        self.manifest.finalized = true;
        self.persist_with(&mut *published)?;
        // The final manifest is the final immutable event, not another transition.
        let bytes = crate::evidence::read_regular_relative(&self.root, "suite-status.json")
            .map_err(|error| error.to_string())?;
        self.publish("suite-manifest.json", &bytes)
            .map_err(|error| error.to_string())?;
        published("suite-manifest.json")?;
        Ok(())
    }

    fn publish_reports(
        &self,
        published: &mut impl FnMut(&str) -> Result<(), String>,
    ) -> Result<(), String> {
        // The teardown receipt is published before the index so the index
        // covers it: a bundle cannot carry a teardown claim the inventory does
        // not account for.
        self.publish(
            TEARDOWN_RELATIVE,
            &serde_json::to_vec_pretty(&SuiteTeardown::build(&self.manifest, &self.teardown))
                .map_err(|error| error.to_string())?,
        )
        .map_err(|error| error.to_string())?;
        published(TEARDOWN_RELATIVE)?;
        let images = gallery_images(&self.manifest, &inventory(&self.root)?);
        self.publish(
            "suite-gallery.json",
            &serde_json::to_vec_pretty(&images).map_err(|error| error.to_string())?,
        )
        .map_err(|error| error.to_string())?;
        published("suite-gallery.json")?;
        self.publish(
            "suite-gallery.html",
            &gallery_html(&self.manifest, &images)?,
        )
        .map_err(|error| error.to_string())?;
        published("suite-gallery.html")?;
        Ok(())
    }
}
