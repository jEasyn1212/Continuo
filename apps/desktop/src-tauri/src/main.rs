#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use continuo_core::api::{envelope,Policy};
use continuo_client::Manager as ExecutionManager;
use serde_json::Value;
use tauri::Manager;
#[tauri::command]
async fn api_call(app:tauri::AppHandle,method:String,params:Value,epoch:Option<String>)->Value{
 match tauri::async_runtime::spawn_blocking(move||envelope(app.state::<ExecutionManager>().call(&method,params,epoch.as_deref()))).await {Ok(v)=>v,Err(_)=>envelope(Err(continuo_core::Error::new("service_unavailable","Application operation failed")))}
}
#[tauri::command]
async fn connection_control(app:tauri::AppHandle,action:String,params:Value)->Value{
 match tauri::async_runtime::spawn_blocking(move||envelope(app.state::<ExecutionManager>().control(&action,params))).await {Ok(v)=>v,Err(_)=>envelope(Err(continuo_core::Error::new("service_unavailable","Connection operation failed")))}
}
fn main(){
 if let Some(result)=continuo_core::process::internal_entry(&std::env::args().skip(1).collect::<Vec<_>>()){if let Err(error)=result{eprintln!("{error}");std::process::exit(1);}return;}
 tauri::Builder::default().setup(|app|{let path=continuo_core::default_data_dir()?;let policy=Policy{writes:true,sync:true,admin:true,probes:false,processes:false};app.manage(ExecutionManager::open(&path,policy,true)?);Ok(())}).invoke_handler(tauri::generate_handler![api_call,connection_control]).run(tauri::generate_context!()).expect("Continuo desktop failed to start");
}
