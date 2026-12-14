from unittest.mock import patch
import tempfile,os,accounts
with tempfile.TemporaryDirectory() as tmp,patch.dict(os.environ,LOCALAPPDATA=tmp),patch.object(accounts,'edge_info',return_value=('msedge.exe',['Default'])),patch.object(accounts.sp,'Popen') as launch:
 for key in ('1','2','1'):
  os.environ['AIHUB_EDGE']='gem-'+key*32
  assert accounts.dispatch('gemini_app','','')['opened']
 opts=[c.args[0][1] for c in launch.call_args_list]
 assert opts[0]==opts[2]!=opts[1] and opts[0].startswith('--user-data-dir=')
 os.environ['AIHUB_EDGE']='gem-../test'
 assert accounts.dispatch('gemini_app','','')['error']=='profile'
 print('PASS Edge paths')
