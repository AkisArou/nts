// Literal shell command words, including commands inside substitutions.
// Quoted arguments and heredoc data cannot turn prose into a command.
export type ShellWord={value:string;dynamic:boolean;start:number;end:number};
export type ShellCommand={name:string;start:number;end:number;args:ShellWord[]};
export type ShellRedirection={operator:string;target:string;dynamic:boolean;start:number;end:number};
export type ShellCommands={commands:ShellCommand[];data:{start:number;end:number}[];redirections:ShellRedirection[];heredocs:{command:ShellCommand|undefined;start:number;end:number;quoted:boolean}[]};

export function shellCommands(source:string):ShellCommands {
  const commands:ShellCommand[]=[],data:ShellCommands['data']=[],redirections:ShellRedirection[]=[],heredocs:ShellCommands['heredocs']=[];
  const prefixes=new Set(['if','then','elif','else','while','until','do','!','time','command','exec','builtin']);
  type Here={delimiter:string;quoted:boolean;tabs:boolean;command:ShellCommand|undefined};
  function arithmetic(start:number,end:number):number {
    let i=start,depth=0;
    while(i<end){
      if(source[i]==='\\'){i+=2;continue;}
      if(source.startsWith('$((',i)){i=arithmetic(i+3,end);continue;}
      if(source.startsWith('$(',i)){i=scan(i+2,end,')');continue;}
      if(source[i]==='`'){i=scan(i+1,end,'`');continue;}
      if(depth===0&&source.startsWith('))',i))return i+2;
      if(source[i]==='(')depth++;else if(source[i]===')')depth--;
      i++;
    }
    return i;
  }
  function substitutions(start:number,end:number):void {
    for(let i=start;i<end;){
      const c=source[i];
      if(c==='\\'){i+=2;continue;}
      if(source.startsWith('$((',i)){i=arithmetic(i+3,end);continue;}
      if(source.startsWith('$(',i)){i=scan(i+2,end,')');continue;}
      if(c==='`'){i=scan(i+1,end,'`');continue;}
      i++;
    }
  }
  function scan(start:number,end:number,stop?:')'|'`'):number {
    let i=start,command=true,word='',wordStart=start,dynamic=false,redirect=false,depth=0,redirectStart=0,redirectOperator='';
    let current:ShellCommand|undefined;
    const pending:Here[]=[];
    const finish=()=>{
      if(!word&&!dynamic)return;
      if(redirect){redirections.push({operator:redirectOperator,target:word,dynamic,start:redirectStart,end:i});redirect=false;}
      else if(command){
        if(!dynamic&&(/^[A-Za-z_][A-Za-z0-9_]*=/.test(word)||prefixes.has(word))){/* The command follows. */}
        else {if(!dynamic){current={name:word,start:wordStart,end:i,args:[]};commands.push(current);}command=false;}
      }else current?.args.push({value:word,dynamic,start:wordStart,end:i});
      word='';dynamic=false;
    };
    const begin=()=>{if(!word&&!dynamic)wordStart=i;};
    while(i<end){
      const c=source[i]!;
      if(c==='\\'){begin();if(source[i+1]!=='\n')word+=source[i+1]??'';i+=2;continue;}
      if(c==='\''||c==='"'){
        begin();const quote=c;i++;
        while(i<end&&source[i]!==quote){
          if(quote==='"'&&source[i]==='\\'){word+=source[i+1]??'';i+=2;continue;}
          if(quote==='"'&&source.startsWith('$((',i)){dynamic=true;i=arithmetic(i+3,end);continue;}
          if(quote==='"'&&source.startsWith('$(',i)){dynamic=true;i=scan(i+2,end,')');continue;}
          if(quote==='"'&&source[i]==='`'){dynamic=true;i=scan(i+1,end,'`');continue;}
          if(quote==='"'&&source[i]==='$')dynamic=true;
          word+=source[i]!;i++;
        }
        i++;continue;
      }
      if(source.startsWith('$((',i)){begin();dynamic=true;i=arithmetic(i+3,end);continue;}
      if(source.startsWith('$(',i)){begin();dynamic=true;i=scan(i+2,end,')');continue;}
      if(source.startsWith('((',i)){finish();i=arithmetic(i+2,end);command=true;continue;}
      if(c==='`'){
        if(stop==='`'){finish();return i+1;}
        begin();dynamic=true;i=scan(i+1,end,'`');continue;
      }
      if(c==='#'&&!word&&!dynamic){while(i<end&&source[i]!=='\n')i++;continue;}
      if(c==='<'||c==='>'){
        const descriptor=/^\d+$/.test(word)?word:'';
        redirectStart=descriptor?wordStart:i;
        if(descriptor)word='';else finish();
        if(source.startsWith('<<',i)&&source[i+2]!=='<'){
          i+=2;const tabs=source[i]==='-';if(tabs)i++;
          while(i<end&&/[ \t]/.test(source[i]!))i++;
          let delimiter='',quoted=false;
          while(i<end&&!/[\s;|&<>]/.test(source[i]!)){
            const q=source[i]!;
            if(q==='\''||q==='"'){
              quoted=true;i++;
              while(i<end&&source[i]!==q){if(source[i]==='\\'&&q==='"'&&i+1<end)i++;delimiter+=source[i++]!;}
              i++;
            }else if(q==='\\'){quoted=true;i++;delimiter+=source[i++]??'';}
            else delimiter+=source[i++]!;
          }
          pending.push({delimiter,quoted,tabs,command:current});
        }else {const operatorStart=i;i++;while(i<end&&source[i]===c)i++;redirectOperator=descriptor+source.slice(operatorStart,i);redirect=true;}
        continue;
      }
      if(c==='\n'){
        finish();command=true;current=undefined;i++;
        for(const here of pending.splice(0)){
          const body=i;let bodyEnd=end;
          while(i<end){
            const newline=source.indexOf('\n',i),lineEnd=newline<0?end:Math.min(end,newline);
            const line=source.slice(i,lineEnd),value=here.tabs?line.replace(/^\t+/,''):line;
            if(value===here.delimiter){bodyEnd=i;i=lineEnd+(lineEnd<end?1:0);break;}
            i=lineEnd+(lineEnd<end?1:0);
          }
          heredocs.push({command:here.command,start:body,end:bodyEnd,quoted:here.quoted});
          if(here.quoted)data.push({start:body,end:bodyEnd});
          else substitutions(body,bodyEnd);
        }
        continue;
      }
      if(/\s/.test(c)){finish();i++;continue;}
      // A redirection's operand ends at a shell operator too. In particular,
      // `$(tr -d '\\n' < roots.json)` must finish at ')', or its scan consumes
      // every later command in the script. Only >&fd / <&fd keep the '&'.
      if(/[;&|(){}]/.test(c)&&!(redirect&&c==='&'&&!word)){
        finish();
        if(c===')'&&stop===')'&&depth===0)return i+1;
        if(c==='(')depth++;else if(c===')')depth--;
        command=true;current=undefined;i++;continue;
      }
      begin();if(c==='$')dynamic=true;word+=c;i++;
    }
    finish();return i;
  }
  scan(0,source.length);
  return {commands:commands.sort((a,b)=>a.start-b.start),data,redirections,heredocs};
}

export type ShellNodeInvocation={command:ShellCommand;script?:ShellWord;code?:ShellWord;arguments:ShellWord[]};
// Prefix commands run their operand as the command. Each consumes only its
// own options (those listed take a separate value); its operand is the next
// command word. The node-entry and signal audits share this one walk.
const PREFIX_VALUES:Readonly<Record<string,readonly string[]>>={
  env:['-u','--unset','-C','--chdir','-S','--split-string'],
  timeout:['-s','--signal','-k','--kill-after'],
  nice:['-n','--adjustment'],
  taskset:[],
  time:['-f','--format','-o','--output'],
  setsid:[],
  nohup:[],
  xargs:['-a','--arg-file','-d','--delimiter','-E','-e','-I','-i','-L','-l','-n','--max-args','-P','--max-procs','-s','--max-chars'],
  sudo:['-u','--user','-g','--group','-C','--close-from','-D','--chdir','-h','--host','-p','--prompt','-R','--chroot','-r','--role','-t','--type','-U','--other-user','-T','--command-timeout'],
  'systemd-run':['-p','--property','-u','--unit','--description','--slice','-E','--setenv','--working-directory','--uid','--gid','--nice','-H','--host','-M','--machine','--on-active','--on-boot','--on-startup','--on-unit-active','--on-unit-inactive','--on-calendar','--timer-property','--path-property','--socket-property','--service-type','--expand-environment'],
};
/** The command a prefixed command line runs: the index of its word in
 * `words` (possibly past the end) and the prefixes that led to it. */
export function commandAfterPrefixes(words:readonly string[]):{at:number;prefixes:string[]}{
  let at=0;const prefixes:string[]=[];
  for(;;){
    const name=words[at]?.split('/').at(-1);
    if(name===undefined||!Object.hasOwn(PREFIX_VALUES,name))return {at,prefixes};
    prefixes.push(name);at++;
    const values=PREFIX_VALUES[name]!;
    if(name==='env'){
      while(at<words.length){const word=words[at]!;if(/^[A-Za-z_]\w*=/.test(word)||['-i','--ignore-environment','--'].includes(word)){at++;continue;}
        if(values.includes(word)){at+=2;continue;}break;}
      continue;
    }
    for(let flag=words[at];flag!==undefined&&flag.startsWith('-')&&flag!=='-';flag=words[at]){
      at++;if(flag==='--')break;
      if(values.includes(flag))at++;
    }
    if(name==='timeout')at++; // duration
    else if(name==='taskset')at++; // mask (or CPU list after -c)
  }
}
/** Node entries and inline programs use the same shell tokens as host reads.
 * Prefixes consume only their own options; their operands never become code. */
export function shellNodeInvocations(shell:ShellCommands,source:string):ShellNodeInvocation[]{
  const result:ShellNodeInvocation[]=[];
  for(const command of shell.commands){
    const words:ShellWord[]=[{value:command.name,dynamic:false,start:command.start,end:command.start+command.name.length},...command.args];
    let at=commandAfterPrefixes(words.map(word=>word.value)).at;
    while(at<words.length){
      const name=words[at]!.value.split('/').at(-1);at++;
      if(name&&/^node(?:$|[-0-9.])/.test(name)){
        let script:ShellWord|undefined,code:ShellWord|undefined;
        while(at<words.length){
          const word=words[at++]!;
          if(['-e','--eval','-p','--print'].includes(word.value)){code=words[at++];break;}
          if(word.value==='--'){script=words[at++];break;}
          if(['--import','--require','-r','--loader','--experimental-loader','--input-type'].includes(word.value)){at++;continue;}
          if(word.value.startsWith('-')&&word.value!=='-')continue;
          script=word;break;
        }
        const here=shell.heredocs.find(row=>row.command===command);
        if(!code&&here&&(!script||script.value==='-'))code={value:source.slice(here.start,here.end),dynamic:!here.quoted,start:here.start,end:here.end};
        result.push({command,...(script?{script}:{}),...(code?{code}:{}),arguments:words.slice(at)});break;
      }else break;
    }
  }
  return result;
}
