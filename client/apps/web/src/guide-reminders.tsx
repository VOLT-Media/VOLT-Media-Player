import { t } from "@volt/web-foundation";
import { useEffect, useState } from "react";
import { Link } from "react-router-dom";
import type { LiveChannel, LiveProgram } from "./live-tv";

const eventName = "volt-guide-reminders-updated";
type Reminder = {channelId:string; channelName:string; program:LiveProgram};
const storageKey = (profile:string) => "volt.guide.reminders.v1/" + profile;

function read(profile:string): Reminder[] {
  try {
    const reminders:unknown = JSON.parse(localStorage.getItem(storageKey(profile)) ?? "[]");
    return Array.isArray(reminders) ? reminders.filter((r:Reminder) => typeof r?.channelId === "string" && typeof r?.program?.title === "string" && r.program.endsAt > Date.now()) : [];
  } catch { return []; }
}
function store(profile:string, reminders:Reminder[]) {
  localStorage.setItem(storageKey(profile), JSON.stringify(reminders));
  window.dispatchEvent(new Event(eventName));
}
function matches(r:Reminder, channelId:string, startsAt:number) {
  return r.channelId === channelId && r.program.startsAt === startsAt;
}
export function RemindButton({profile,channel,program}:{profile:string;channel:LiveChannel;program:LiveProgram}) {
  const [reminders,setReminders] = useState(() => read(profile));
  const [error,setError] = useState("");
  useEffect(() => {
    const refresh=()=>setReminders(read(profile));
    window.addEventListener(eventName,refresh); window.addEventListener("storage",refresh);
    return ()=>{window.removeEventListener(eventName,refresh);window.removeEventListener("storage",refresh);};
  },[profile]);
  const saved = reminders.some(r=>matches(r,channel.id,program.startsAt));
  if (program.startsAt <= Date.now()) return null;
  return <><button className="secondary-button" aria-pressed={saved} onClick={()=>{
    try {
      const existing=read(profile).filter(r=>!matches(r,channel.id,program.startsAt));
      store(profile,saved ? existing : [...existing,{channelId:channel.id,channelName:channel.name,program}]);
      setError("");
    } catch {setError(t("This browser could not save the reminder."));}
  }}>{saved ? t("Remove reminder") : t("Remind me")}</button><small className="reminder-help">{error || t("VOLT shows reminders while this player is open.")}</small></>;
}

export function GuideReminderAlerts({profile}:{profile:string}) {
  const [due,setDue] = useState<Reminder[]>([]);
  useEffect(()=>{
    const check=()=>setDue(read(profile).filter(r=>r.program.startsAt <= Date.now()));
    check();
    const timer=window.setInterval(check,15000);
    for(const event of [eventName,"storage","focus"]) window.addEventListener(event,check);
    return ()=>{window.clearInterval(timer);for(const event of [eventName,"storage","focus"]) window.removeEventListener(event,check);};
  },[profile]);
  if (!due.length) return null;
  const first = due[0];
  const dismiss=()=>{try {store(profile,read(profile).filter(r=>!matches(r,first.channelId,first.program.startsAt)));} catch {setDue(due.slice(1));}};
  return <aside className="guide-reminder-alert" role="status"><span className="eyebrow">{t("Live TV reminder")}</span>
    <strong>{first.program.title}</strong><small>{t("Now on {channelName}", { channelName: first.channelName })}</small>
    <div><Link to={"/player/live-tv?channel="+encodeURIComponent(first.channelId)} onClick={dismiss}>{t("Open channel")}</Link><button onClick={dismiss}>{t("Dismiss")}</button></div></aside>;
}
