-- Voice: Azure Speech as a second kind of AI provider. Listening (speech to
-- text) and speaking (text to speech) are models like any other, so staff
-- add them in Admin → AI models and their use is recorded and charged the
-- same way.
--
-- A listening model's deployment is the language it hears (e.g. bn-IN,
-- en-US); a speaking model's deployment is the voice name (e.g.
-- bn-BD-NabanitaNeural). Both start with the language, which is how the
-- right one is picked for what the person speaks or reads.
--
-- Prices: listening counts seconds of audio, speaking counts characters,
-- both per million (stored in input_price).

ALTER TABLE ai_providers DROP CONSTRAINT ai_providers_kind_check;
ALTER TABLE ai_providers ADD CONSTRAINT ai_providers_kind_check
    CHECK (kind IN ('azure_openai', 'azure_speech'));

ALTER TABLE ai_models DROP CONSTRAINT ai_models_kind_check;
ALTER TABLE ai_models ADD CONSTRAINT ai_models_kind_check
    CHECK (kind IN ('chat', 'embedding', 'speech_to_text', 'text_to_speech'));

ALTER TABLE ai_usage DROP CONSTRAINT ai_usage_purpose_check;
ALTER TABLE ai_usage ADD CONSTRAINT ai_usage_purpose_check
    CHECK (purpose IN ('test', 'agent', 'knowledge', 'workflow', 'planner', 'task', 'widget', 'voice'));
ALTER TABLE ai_usage DROP CONSTRAINT ai_usage_tenant_check;
ALTER TABLE ai_usage ADD CONSTRAINT ai_usage_tenant_check
    CHECK ((purpose IN ('agent', 'knowledge', 'workflow', 'planner', 'task', 'widget', 'voice')) = (tenant_id IS NOT NULL));
