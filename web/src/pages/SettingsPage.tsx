import { ArtifactSourcesTab } from "../components/settings/ArtifactSourcesTab";
import { OrchestrationAssetsTab } from "../components/settings/OrchestrationAssetsTab";

export interface SettingsPageProps {
  mode: "sources" | "assets";
}

export function SettingsPage({ mode }: SettingsPageProps) {
  return (
    <div
      className="space-y-3 w-full min-w-0 flex-1 flex flex-col"
      data-testid={mode === "sources" ? "sources-page" : "assets-page"}
    >
      {mode === "sources" ? <ArtifactSourcesTab /> : <OrchestrationAssetsTab />}
    </div>
  );
}
