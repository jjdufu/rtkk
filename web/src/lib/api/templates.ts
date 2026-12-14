import { apiRequest } from "./client";

export interface RenderedTemplateFile {
  name: string;
  source_template: string;
  format: string;
  content: string;
  sha256: string;
  syntax_valid: boolean;
  validation_error: string | null;
}

export interface RenderTemplatesResponse {
  cluster_id: string;
  host: string;
  files: RenderedTemplateFile[];
}

export function renderHostTemplates(
  cid: string,
  host: string,
  templates: string[] = ["all"],
): Promise<RenderTemplatesResponse> {
  return apiRequest<RenderTemplatesResponse>(
    `/api/v1/clusters/${encodeURIComponent(cid)}/templates/render`,
    {
      method: "POST",
      body: { host, templates },
    },
  );
}
