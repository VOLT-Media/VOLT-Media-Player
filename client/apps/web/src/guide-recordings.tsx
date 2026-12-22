import { useCallback, useEffect, useState } from "react";
import { resolveBrowserEndpoint, locale, msg, t } from "@volt/web-foundation";
import { BrowserTransportAdapter } from "./runtime/adapters";
import type { VoltRuntimeLike } from "./runtime/module";
import type { LiveChannel, LiveProgram } from "./live-tv";

export type Recording = { id:string; channelId:string; channelName:string; title:string; startsAt:number; endsAt:number; status:string; message?:string | null };
const fields="{id channelId channelName title startsAt endsAt status message}";
const list=`query GuideRecordings { liveTvRecordings: liveTvRecordingList ${fields} }`;
const schedule=`mutation ScheduleGuideRecording($channelId:String!,$startsAt:Long!){recordLiveTvProgramme(channelId:$channelId,startsAt:$startsAt)${fields}}`;
const remove="mutation DeleteGuideRecording($id:String!){deleteLiveTvRecording(id:$id)}";
const cancel=`mutation CancelGuideRecording($id:String!){stopLiveTvRecording(id:$id)${fields}}`;

export function useDvr(runtime:VoltRuntimeLike, enabled:boolean, profile?:string) {
  const [items,setItems]=useState<Recording[]>([]);
  const [error,setError]=useState("");
  const [pending,setPending]=useState(false);
  const [revision,setRevision]=useState(0);
  const request=useCallback(async (query:string, variables:Record<string,string | number>)=>{
    const api=new BrowserTransportAdapter(resolveBrowserEndpoint());
    const response=await api.execute({query,variables,access_token:runtime.authSnapshot().access_token}) as {data?:Record<string,unknown>;errors?:Array<{message:string}>};
    if(response.errors?.length || !response.data) throw new Error(response.errors?.[0]?.message || t("The recording server is unavailable."));
    return response.data;
  },[runtime]);
  useEffect(()=>{
    if(!enabled || !profile) {setItems([]);setError("");return;}
    let active=true;
    const load=()=>{void request(list,{}).then(data=>{if(active){setItems(data.liveTvRecordings as Recording[]);setError("");}}).catch(reason=>{if(active)setError(String(reason instanceof Error ? reason.message : reason));});};
    load();const clock=setInterval(load,30000);
    return ()=>{active=false;clearInterval(clock);};
  },[enabled,profile,request,revision]);
  async function update(query:string,variables:Record<string,string | number>) {
    setPending(true);setError("");
    try {await request(query,variables);setRevision(value=>value+1);}
    catch(reason){setError(reason instanceof Error ? reason.message : t("The recording could not be changed."));}
    finally{setPending(false);}
  }
  return {items,error,pending,retry:()=>setRevision(value=>value+1),
    record:(channel:LiveChannel,program:LiveProgram)=>update(schedule,{channelId:channel.id,startsAt:program.startsAt}),
    cancel:(id:string)=>update(cancel,{id}),
    remove:(id:string)=>update(remove,{id})};
}

const recordingStatus:Record<string,string>={scheduled:msg("Scheduled"),recording:msg("Recording now"),completed:msg("Recorded"),cancelled:msg("Cancelled"),failed:msg("Failed"),interrupted:msg("Interrupted")};
export function RecordingList({dvr,onPlay}:{dvr:ReturnType<typeof useDvr>;onPlay:(recording:Recording,origin:HTMLButtonElement)=>void}) {
  const [confirm,setConfirm]=useState("");
  // What is on now and next comes first, then everything recorded, newest first.
  const active=(item:Recording)=>item.status === "scheduled" || item.status === "recording";
  const items=[...dvr.items].sort((a,b)=>Number(active(b))-Number(active(a)) || (active(a) ? a.startsAt-b.startsAt : b.startsAt-a.startsAt));
  return <section className="guide-recordings"><h2>{t("Recordings")}</h2>
    {dvr.error && <p role="alert">{dvr.error} <button className="text-button" onClick={dvr.retry}>{t("Retry recordings")}</button></p>}
    {!dvr.error && !dvr.items.length && <p>{t("Select a programme in the guide to schedule a recording.")}</p>}
    <ul className="stack">{items.map(item=><li key={item.id}>
      <strong>{item.title}</strong><span>{item.channelName} · {new Date(item.startsAt).toLocaleString(locale())}</span>
      <span className="recording-badge">{recordingStatus[item.status] ? t(recordingStatus[item.status]) : item.status}</span>{item.message && <small>{item.message}</small>}
      {confirm===item.id ? <span className="recording-actions"><button autoFocus className="secondary-button" disabled={dvr.pending} onClick={()=>{void (active(item) ? dvr.cancel(item.id) : dvr.remove(item.id));setConfirm("");}}>{active(item) ? t("Confirm cancellation") : t("Delete for good")}</button> <button className="text-button" onClick={()=>setConfirm("")}>{t("Keep recording")}</button></span>
        : <span className="recording-actions">{item.status === "completed" && <button className="primary-button" aria-label={t("Play recording of {title}", { title: item.title })} onClick={event=>onPlay(item,event.currentTarget)}>{`▶ ${t("Play")}`}</button>}
          <button className="text-button" aria-label={active(item) ? t("Cancel recording of {title}", { title: item.title }) : t("Delete recording of {title}", { title: item.title })} onClick={()=>setConfirm(item.id)}>{active(item) ? t("Cancel recording") : t("Delete")}</button></span>}
    </li>)}</ul></section>;
}
