// The open issues' own words, body and every comment: the one GitHub read the
// hourly count's kinds take their open-issue citations from (run-retention.ts
// for full-check runs, issue-scratch.ts for issue scratch). A page that comes
// back incomplete makes the whole read fail, never a shorter list.

export type GhRead = (args: string[]) => string;
export type OpenIssueText = {number: number; text: string};

type Page<T> = {nodes:T[]; pageInfo:{hasNextPage:boolean;endCursor:string|null}};
type Comment = {body:string};
type OpenIssue = {number:number;body:string;comments:Page<Comment>};
const pageInfo = 'pageInfo { hasNextPage endCursor }';
const issueQuery = `query($owner:String!, $repo:String!, $cursor:String) {
  repository(owner:$owner,name:$repo) { issues(states:OPEN,first:50,after:$cursor) {
    ${pageInfo} nodes { number body comments(first:30) { ${pageInfo} nodes { body } } }
  } }
}`;
const commentQuery = `query($owner:String!, $repo:String!, $number:Int!, $cursor:String) {
  repository(owner:$owner,name:$repo) { issue(number:$number) {
    comments(first:100,after:$cursor) { ${pageInfo} nodes { body } }
  } }
}`;

function githubPages<T>(first: Page<T>, next: (cursor: string) => Page<T>): T[] {
  const nodes: T[] = [], cursors = new Set<string>();
  let page = first;
  for(;;){
    if(!Array.isArray(page?.nodes)||typeof page.pageInfo?.hasNextPage!=='boolean')throw Error('incomplete GitHub page');
    nodes.push(...page.nodes);
    if(!page.pageInfo.hasNextPage)return nodes;
    const cursor = page.pageInfo.endCursor;
    if(typeof cursor!=='string'||!cursor||cursors.has(cursor))throw Error('incomplete GitHub pagination');
    cursors.add(cursor);
    page = next(cursor);
  }
}

/** Every open issue with its body and comments joined, by number. */
export function readOpenIssueTexts(gh: GhRead): OpenIssueText[] {
  const github = <T>(query: string, cursor?: string, number?: number): T => {
    const args = ['api','graphql','-f','query='+query,'-F','owner={owner}','-F','repo={repo}'];
    if(cursor!==undefined)args.push('-f','cursor='+cursor);
    if(number!==undefined)args.push('-F','number='+number);
    const response = JSON.parse(gh(args)) as {data?:{repository?:T};errors?:unknown};
    if(response.errors||!response.data?.repository)throw Error('incomplete GitHub response');
    return response.data.repository;
  };
  try{
    const issues = (cursor?: string) => github<{issues:Page<OpenIssue>}>(issueQuery,cursor).issues;
    return githubPages(issues(),issues).map(issue=>{
      if(!Number.isSafeInteger(issue.number)||typeof issue.body!=='string')throw Error('invalid open issue');
      const comments = githubPages(issue.comments,cursor=>github<{issue:{comments:Page<Comment>}}>(commentQuery,cursor,issue.number).issue.comments);
      if(comments.some(comment=>typeof comment?.body!=='string'))throw Error(`invalid comment on #${issue.number}`);
      return {number:issue.number,text:[issue.body,...comments.map(comment=>comment.body)].join('\n')};
    });
  }catch(error){throw Error(`open issue citations unavailable (${String(error)})`,{cause:error});}
}

/** One read for every caller, its failure included: a count reads GitHub once. */
export function once<T>(read: () => T): () => T {
  let done: {value: T} | {error: unknown} | undefined;
  return () => {
    if(!done){try{done={value:read()};}catch(error){done={error};}}
    if('error' in done)throw done.error;
    return done.value;
  };
}
