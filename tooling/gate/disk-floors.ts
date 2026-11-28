// The disk floor and reclamation watermarks of each filesystem jobs write: the
// one table disk admission (disk-capacity.ts), reclamation and the run
// temporaries' failed-run bound read. A leaf, so any owner can name a floor.
const GiB=2**30;

/** One filesystem's admission floor and reclamation watermarks, in free bytes.
 * Below `lowBytes` the hourly upkeep reclaims; an admission below `floorBytes`
 * reclaims too; either stops once free reaches `highBytes`. */
export type DiskFloor={mount:string;floorBytes:number;lowBytes:number;highBytes:number};
/** The filesystems jobs write, by mount point. The low watermark sits one real
 * cold target (pool/18's: 12.8 GB) above the floor, the high one two. */
export const DISK_FLOORS:readonly DiskFloor[]=[
  {mount:'/',floorBytes:40*GiB,lowBytes:52*GiB,highBytes:64*GiB},
  {mount:'/mnt/nts-data',floorBytes:40*GiB,lowBytes:52*GiB,highBytes:64*GiB},
];
/** The floor of the filesystem mounted at `mount`; an undeclared one is refused by name. */
export function diskFloor(mount:string,floors:readonly DiskFloor[]=DISK_FLOORS):DiskFloor{
  const row=floors.find(row=>row.mount===mount);
  if(!row)throw Error(`no disk floor is declared for the filesystem mounted at ${mount}; add its row to DISK_FLOORS (disk-floors.ts)`);
  return row;
}
