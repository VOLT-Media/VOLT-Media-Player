declare module "../../pkg/volt_client_wasm.js" {
  export default function init(): Promise<void>;

  export class VoltRuntime {
    constructor(endpoint: string, transport: unknown, storage: unknown);
  }
}
