-- AI providers: OpenAI and Anthropic (Claude) next to Azure.
-- Additive: the kind list only grows.

ALTER TABLE ai_providers DROP CONSTRAINT ai_providers_kind_check;
ALTER TABLE ai_providers ADD CONSTRAINT ai_providers_kind_check
    CHECK (kind IN ('azure_openai', 'azure_speech', 'openai', 'anthropic'));
