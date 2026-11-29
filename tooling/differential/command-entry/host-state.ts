import {ToolingInstrumentError} from './instrument.ts';

/** Machine state, as classified by the owner of the failed operation. */
export class HostStateError extends ToolingInstrumentError{
  declare readonly kind:'tooling-setup'|'tooling-cleanup'|'user-manager';
  constructor(kind:HostStateError['kind'],reason:string,options?:ErrorOptions){super(kind,reason,options);this.name='HostStateError';}
}

export type UserManagerPhase='tooling-setup'|'tooling-cleanup';

/** The user manager did not answer. Phase says which operation was in flight. */
export abstract class UserManagerError extends HostStateError{
  declare readonly kind:'user-manager';
  readonly phase:UserManagerPhase;
  constructor(phase:UserManagerPhase,reason:string,options?:ErrorOptions){super('user-manager',reason,options);this.phase=phase;}
  within(context:string):UserManagerError{
    const Same=this.constructor as new(phase:UserManagerPhase,reason:string,options?:ErrorOptions)=>UserManagerError;
    return new Same(this.phase,`${context}: ${this.message}`,{cause:this});
  }
}
export class UserBusUnreachableError extends UserManagerError{
  constructor(phase:UserManagerPhase,reason:string,options?:ErrorOptions){super(phase,reason,options);this.name='UserBusUnreachableError';}
}
export class UserManagerSignalError extends UserManagerError{
  constructor(phase:UserManagerPhase,reason:string,options?:ErrorOptions){super(phase,reason,options);this.name='UserManagerSignalError';}
}
