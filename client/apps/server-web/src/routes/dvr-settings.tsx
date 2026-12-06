import { useState, type FormEvent } from "react";
import { expectGraphqlResult } from "../graphql";
import { useSessionClient } from "../session";
import type { TunerSettings } from "./tv-guide-page";

export type DvrConfig = {directory:string;prePaddingMinutes:number;postPaddingMinutes:number;retentionDays:number};
const query="mutation ConfigureDvr($directory:String!,$prePaddingMinutes:Int!,$postPaddingMinutes:Int!,$retentionDays:Int!){configureLiveTvDvr(directory:$directory,prePaddingMinutes:$prePaddingMinutes,postPaddingMinutes:$postPaddingMinutes,retentionDays:$retentionDays)}";
export function DvrSettings({config,onSave}:{config:DvrConfig;onSave:(next:TunerSettings)=>void}) {
  const client=useSessionClient();
  const [draft,setDraft]=useState(config);
  const [busy,setBusy]=useState(false);
  const [error,setError]=useState("");
  const [saved,setSaved]=useState(false);
  const changed=JSON.stringify(draft)!==JSON.stringify(config);
  async function submit(e:FormEvent){
    e.preventDefault();setBusy(true);setError("");setSaved(false);
    try{const data=await expectGraphqlResult<{configureLiveTvDvr:TunerSettings},DvrConfig>(client.mutation(query,draft).toPromise());onSave(data.configureLiveTvDvr);setSaved(true);}
    catch(reason){setError(reason instanceof Error ? reason.message : "Recording settings could not be saved.");}finally{setBusy(false);}
  }
  return <form className="tv-settings-card stack" onSubmit={submit}><h2>Recording settings</h2>
    <label>Recording folder on the server<input value={draft.directory} onChange={e=>{setSaved(false);setDraft({...draft,directory:e.target.value});}}/></label>
    <p className="field-help">Volt saves supported tuner streams as MPEG-TS files in this folder.</p>
    {([["prePaddingMinutes","Start recording early (minutes)",120],["postPaddingMinutes","Finish recording late (minutes)",120],["retentionDays","Keep recordings (days)",3650]] as const).map(([key,label,max])=><label key={key}>{label}<input type="number" min={0} max={max} required value={draft[key]} onChange={e=>{setSaved(false);setDraft({...draft,[key]:e.target.valueAsNumber});}}/></label>)}
    <p className="field-help">A retention period of zero keeps completed recordings until you remove them.</p>
    <div className="card-actions"><button className="primary-button" disabled={!changed || busy}>Save recording settings</button><button type="button" className="secondary-button" disabled={!changed || busy} onClick={()=>{setDraft(config);setError("");}}>Discard changes</button></div>
    {saved && <p role="status">Recording settings saved.</p>}{error && <p role="alert">{error}</p>}</form>;
}
