import { resolveBrowserEndpoint } from "@volt/web-foundation";
import { createVoltGraphqlClient, expectGraphqlResult } from "../graphql";

export type ManagedLibraryDraft = {
  name: string;
  collectionType: string | null;
  paths: string[];
};

export type ManagedLibrary = ManagedLibraryDraft & { id: string };

const fields = "id name collectionType paths";

async function configureLibrary(accessToken: string | null, input: ManagedLibraryDraft & { id?: string }) {
  const client = createVoltGraphqlClient(resolveBrowserEndpoint(), accessToken);
  const data = await expectGraphqlResult(client.mutation<{ configureLibraryRoot: ManagedLibrary }>(
    `mutation ConfigureLibraryRoot($input: ConfigureLibraryRootInput!) {
       configureLibraryRoot(input: $input) { ${fields} }
     }`, { input },
  ));
  return data.configureLibraryRoot;
}

export function createManagedLibrary(accessToken: string | null, draft: ManagedLibraryDraft) {
  return configureLibrary(accessToken, draft);
}

export function updateManagedLibrary(accessToken: string | null, id: string, draft: ManagedLibraryDraft) {
  return configureLibrary(accessToken, { ...draft, id });
}

export async function deleteManagedLibrary(accessToken: string | null, id: string): Promise<void> {
  const client = createVoltGraphqlClient(resolveBrowserEndpoint(), accessToken);
  await expectGraphqlResult(client.mutation<{ deleteLibraryRoot: boolean }>(
    "mutation DeleteLibraryRoot($id: String!) { deleteLibraryRoot(id: $id) }", { id },
  ));
}
