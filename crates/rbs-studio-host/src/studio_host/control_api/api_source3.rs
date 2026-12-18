//! Control API answers, from `SourceResetChrome` on, `system.info` and `permissions.status` (ADR-0159 decision 8; routed by `ApiTarget::run`).

use super::*;

impl ApiTarget<'_> {
    pub(super) fn answer_source3(
        &mut self,
        command: rbs_api::Command,
    ) -> Result<Response, ApiError> {
        use rbs_api::Command as C;
        let notify = self.notify;
        let host = &mut *self.host;
        match command {
            // ADR-0262: the root's OS facts and the live adapter.
            C::SystemInfo => Ok(Response::SystemInfo(host.seams.system_info(&host.gpu))),
            // ADR-0141 decision 13: read only, never prompts.
            C::PermissionsStatus => Ok(Response::PermissionsStatus(
                super::api_permissions::permissions_status(&host.adapters.sources),
            )),
            C::SourceResetChrome(p) => {
                if host
                    .reset_display_chrome(SourceId::from_raw(p.source))
                    .map_err(|e| refused(&e))?
                {
                    host.apply(notify);
                }
                Ok(Response::Done(Empty {}))
            }
            // Answered by the endpoint; never reaches a target.
            // `tokens.*` are answered before (`WithTokens`) when the API was attached
            // with the settings.
            C::EventsSubscribe(_) | C::TokensList | C::TokensCreate(_) | C::TokensRevoke(_) => {
                Err(rbs_api::control::unsupported(&command))
            }
            // Routed elsewhere by `ApiTarget::run`.
            _ => Err(rbs_api::control::unsupported(&command)),
        }
    }
}
