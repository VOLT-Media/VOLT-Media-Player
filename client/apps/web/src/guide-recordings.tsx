import { useCallback, useEffect, useState } from "react";
import { resolveBrowserEndpoint } from "@volt/web-foundation";
import { BrowserTransportAdapter } from "./runtime/adapters";
import type { VoltRuntimeLike } from "./runtime/module";
import type { LiveChannel, LiveProgram } from "./live-tv";

type Recording = { id:string; channelId:string; channelName:string; title:string; startsAt:number; endsAt:number; status:string; message?:string };
const list="query GuideRecordings { liveTvRecordings }";
const schedule="mutation ScheduleGuideRecording($channelId:String!,$startsAt:String!){scheduleLiveTvRecording(channelId:$channelId,startsAt:$startsAt)}";
const cancel="mutation CancelGuideRecording($id:String!){cancelLiveTvRecording(id:$id)}";

export function useDvr(runtime:VoltRuntimeLike, enabled:boolean, profile?:string) {
  const [items,setItems]=useState<Recording[]>([]);
  const [error,setError]=useState("");
  const [pending,setPending]=useState(false);
  const [revision,setRevision]=useState(0);
  const request=useCallback(async (query:string, variables:Record<string,string>)=>{
    const api=new BrowserTransportAdapter(resolveBrowserEndpoint());
    const response=await api.execute({query,variables,access_token:runtime.authSnapshot().access_token}) as {data?:Record<string,unknown>;errors?:Array<{message:string}>};
    if(response.errors?.length || !response.data) throw new Error(response.errors?.[0]?.message || "The recording server is unavailable.");
    return response.data;
  },[runtime]);
  useEffect(()=>{
    if(!enabled || !profile) {setItems([]);setError("");return;}
    let active=true;
    const load=()=>{void request(list,{}).then(data=>{if(active){setItems(data.liveTvRecordings as Recording[]);setError("");}}).catch(reason=>{if(active)setError(String(reason instanceof Error ? reason.message : reason));});};
    load();const clock=setInterval(load,30000);
    return ()=>{active=false;clearInterval(clock);};
  },[enabled,profile,request,revision]);
  async function update(query:string,variables:Record<string,string>) {
    setPending(true);setError("");
    try {await request(query,variables);setRevision(value=>value+1);}
    catch(reason){setError(reason instanceof Error ? reason.message : "The recording could not be changed.");}
    finally{setPending(false);}
  }
  return {items,error,pending,retry:()=>setRevision(value=>value+1),
    record:(channel:LiveChannel,program:LiveProgram)=>update(schedule,{channelId:channel.id,startsAt:String(program.startsAt)}),
    cancel:(id:string)=>update(cancel,{id})};
}

export function RecordingList({dvr}:{dvr:ReturnType<typeof useDvr>}) {
  const [confirm,setConfirm]=useState("");
  return <section className="guide-recordings"><h2>Recordings</h2>
    {dvr.error && <p role="alert">{dvr.error} <button className="text-button" onClick={dvr.retry}>Retry recordings</button></p>}
    {!dvr.error && !dvr.items.length && <p>Select a programme in the guide to schedule a recording.</p>}
    <ul className="stack">{dvr.items.map(item=><li key={item.id}>
      <strong>{item.title}</strong><span>{item.channelName} · {new Date(item.startsAt).toLocaleString()}</span>
      <span className="recording-badge">{item.status}</span>{item.message && <small>{item.message}</small>}
      {(item.status === "scheduled" || item.status === "recording") && (confirm===item.id ? <span><button className="secondary-button" disabled={dvr.pending} onClick={()=>{void dvr.cancel(item.id);setConfirm("");}}>Confirm cancellation</button> <button className="text-button" onClick={()=>setConfirm("")}>Keep recording</button></span>
        : <button className="text-button" onClick={()=>setConfirm(item.id)}>Cancel recording</button>)}
    </li>)}</ul></section>;
}
